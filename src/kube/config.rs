use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use nix::libc::{O_NOFOLLOW, O_NONBLOCK};
use serde::Deserialize;

const MAX_BYTES: u64 = 1024 * 1024;
const MAX_CONTEXTS: usize = 1024;
const MAX_TIME: Duration = Duration::from_millis(100);

// Only this projection survives a refresh. Never deserialize users or clusters.
#[derive(Default)]
pub(super) struct Config {
    current: Option<String>,
    namespaces: HashMap<String, String>,
}

impl Config {
    pub(super) fn resolve(
        &self,
        context: Option<&str>,
        namespace: Option<&str>,
    ) -> Option<(String, String)> {
        let name = context.or(self.current.as_deref())?;
        let namespace = namespace.unwrap_or(self.namespaces.get(name)?);
        valid(namespace).then(|| (name.to_owned(), namespace.to_owned()))
    }

    fn merge(&mut self, document: Document) -> Option<()> {
        if document.kind.is_some_and(|k| k != "Config")
            || document.api_version.is_some_and(|v| v != "v1")
        {
            return None;
        }
        if self.current.is_none() {
            self.current = document.current_context.filter(|s| !s.is_empty());
        }
        // Duplicates within a file are invalid. Across files the first entire
        // entry wins, even if it didn't specify a namespace.
        let mut seen = HashSet::new();
        for entry in document.contexts.as_deref().unwrap_or_default() {
            let namespace = entry
                .context
                .namespace
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("default");
            if !valid(&entry.name) || !valid(namespace) || !seen.insert(&entry.name) {
                return None;
            }
            self.namespaces
                .entry(entry.name.clone())
                .or_insert_with(|| namespace.to_owned());
            if self.namespaces.len() > MAX_CONTEXTS {
                return None;
            }
        }
        Some(())
    }
}

fn valid(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

#[derive(Deserialize)]
struct Document {
    kind: Option<String>,
    #[serde(rename = "apiVersion")]
    api_version: Option<String>,
    #[serde(rename = "current-context")]
    current_context: Option<String>,
    contexts: Option<Vec<NamedContext>>,
}

#[derive(Deserialize)]
struct NamedContext {
    name: String,
    context: Context,
}

#[derive(Deserialize)]
struct Context {
    namespace: Option<String>,
}

fn parse(text: &str) -> Option<Document> {
    let options = serde_saphyr::options! {
        with_snippet: false,
        reject_unsupported_tags: true,
        merge_keys: serde_saphyr::MergeKeyPolicy::Error,
        budget: serde_saphyr::budget! {
            max_depth: 32,
            flow_nesting_limit: 32,
            max_events: 65536,
            max_nodes: 32768,
            max_documents: 1,
            max_anchors: 0,
            max_aliases: 0,
        },
    };
    serde_saphyr::from_str_with_options(text, options).ok()
}

#[derive(PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    fn new(meta: Metadata) -> Option<Self> {
        meta.is_file().then(|| Self {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        })
    }
}

#[derive(Default)]
pub(super) struct Cache {
    files: Vec<(PathBuf, Stamp)>,
    config: Option<Config>,
}

impl Cache {
    pub(super) fn refresh(&mut self, paths: &[PathBuf], explicit: bool) -> Option<&Config> {
        // The caller's worker timeout covers blocking syscalls and individual parses.
        let deadline = Instant::now() + MAX_TIME;
        let local = crate::completion::local_resolver();
        let mut files = Vec::new();
        let mut remaining = MAX_BYTES;
        for path in paths {
            if Instant::now() >= deadline {
                return None;
            }
            let resolved = match local(path) {
                Ok(p) => p,
                Err(e) if !explicit && e.kind() == ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            let stamp = Stamp::new(fs::symlink_metadata(&resolved).ok()?)?;
            remaining = remaining.checked_sub(stamp.len)?;
            files.push((resolved, stamp));
        }
        if files.is_empty() || Instant::now() >= deadline {
            return None;
        }
        if files != self.files {
            let mut config = Config::default();
            for (path, stamp) in &files {
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(O_NONBLOCK | O_NOFOLLOW)
                    .open(path)
                    .ok()?;
                // Recheck after open in case a different file replaced the path.
                if Stamp::new(file.metadata().ok()?)? != *stamp {
                    return None;
                }
                let mut text = String::new();
                (&file).take(stamp.len + 1).read_to_string(&mut text).ok()?;
                if text.len() as u64 != stamp.len
                    || Stamp::new(file.metadata().ok()?)? != *stamp
                    || Instant::now() >= deadline
                {
                    return None;
                }
                if !text.is_empty() && parse(&text).and_then(|doc| config.merge(doc)).is_none() {
                    // Cache deterministic failures, not transient I/O errors or timeouts.
                    self.files = files;
                    self.config = None;
                    return None;
                }
                if Instant::now() >= deadline {
                    return None;
                }
            }
            // A rename during parsing need not change the open descriptor.
            for (path, stamp) in &files {
                if Stamp::new(fs::symlink_metadata(path).ok()?)? != *stamp
                    || Instant::now() >= deadline
                {
                    return None;
                }
            }
            self.files = files;
            self.config = (!config.namespaces.is_empty()).then_some(config);
        }
        self.config.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV: &str = "current-context: dev\ncontexts: [{name: dev, context: {}}]\n";

    #[test]
    fn explicit_context_without_current_and_namespace_overrides() {
        let mut config = Config::default();
        config
            .merge(parse("contexts: [{name: dev, context: {namespace: team}}]").unwrap())
            .unwrap();
        assert_eq!(config.resolve(None, None), None);
        assert_eq!(config.resolve(Some("missing"), Some("ns")), None);
        assert_eq!(
            config.resolve(Some("dev"), None),
            Some(("dev".into(), "team".into()))
        );
        assert_eq!(
            config.resolve(Some("dev"), Some("ns")),
            Some(("dev".into(), "ns".into()))
        );
    }

    #[test]
    fn ordered_merge_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [dir.path().join("a"), dir.path().join("b")];
        let mut cache = Cache::default();
        assert!(cache.refresh(&paths, false).is_none());
        assert!(cache.refresh(&paths[..1], true).is_none());
        fs::write(&paths[1], DEV).unwrap();
        assert_eq!(
            cache.refresh(&paths, false).unwrap().resolve(None, None),
            Some(("dev".into(), "default".into()))
        );
        fs::write(&paths[0], "current-context: prod\ncontexts:\n- name: dev\n  context: {namespace: team}\n- name: prod\n  context: {}\n").unwrap();
        let config = cache.refresh(&paths, false).unwrap();
        assert_eq!(
            config.resolve(None, None),
            Some(("prod".into(), "default".into()))
        );
        assert_eq!(
            config.resolve(Some("dev"), None),
            Some(("dev".into(), "team".into()))
        );
        assert_eq!(
            cache
                .refresh(&[paths[1].clone(), paths[0].clone()], false)
                .unwrap()
                .resolve(None, None),
            Some(("dev".into(), "default".into()))
        );
        fs::write(&paths[1], "contexts: [").unwrap();
        assert!(cache.refresh(&paths, false).is_none());
    }

    #[test]
    fn replacements_errors_and_removal_never_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [dir.path().join("config")];
        let mut cache = Cache::default();
        fs::write(&paths[0], DEV).unwrap();
        assert!(cache.refresh(&paths, true).is_some());
        let replacement = dir.path().join("new");
        fs::write(&replacement, DEV.replace("dev", "ops")).unwrap();
        fs::rename(replacement, &paths[0]).unwrap();
        assert_eq!(
            cache.refresh(&paths, true).unwrap().resolve(None, None),
            Some(("ops".into(), "default".into()))
        );
        fs::write(&paths[0], "contexts: [").unwrap();
        assert!(cache.refresh(&paths, true).is_none());
        fs::remove_file(&paths[0]).unwrap();
        assert!(cache.refresh(&paths, true).is_none());
        assert!(cache.refresh(&[dir.path().to_owned()], true).is_none());
    }

    #[test]
    fn ignores_authentication_and_exec() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker");
        let text = format!(
            "{DEV}users:\n- name: test\n  user:\n    token: ignored\n    exec:\n      command: touch\n      args: ['{}']\n",
            marker.display()
        );
        let mut config = Config::default();
        config.merge(parse(&text).unwrap()).unwrap();
        assert!(config.resolve(None, None).is_some());
        assert!(!marker.exists());
    }

    #[test]
    fn rejects_ambiguous_and_excessive_input() {
        let mut config = Config::default();
        assert!(
            config
                .merge(parse("contexts: [{name: x, context: {}}, {name: x, context: {}}]").unwrap())
                .is_none()
        );
        assert!(parse(&format!("{DEV}current-context: other")).is_none());
        assert!(parse(&format!("{DEV}users: {}{}", "[".repeat(40), "]".repeat(40))).is_none());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert!(Cache::default().refresh(&[path], true).is_none());
    }
}
