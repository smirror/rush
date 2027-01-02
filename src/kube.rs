//! Kubernetes prompt data. Only the reader thread touches kubeconfig files;
//! every request gets its own reply, never the result of a previous request.
mod config;
mod input;

use crate::{navigation::unsafe_char, settings::Settings};
use input::Overrides;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Preferences {
    production: BTreeSet<String>,
    aliases: BTreeMap<String, String>,
    always: bool,
}

pub(crate) enum Directive {
    Register(String),
    Alias(String, String),
    ResetProduction,
    ResetAliases,
    Always(bool),
}

impl Directive {
    pub fn parse(key: &str, args: &[String]) -> Result<Self, String> {
        if args
            .iter()
            .any(|v| v.trim().is_empty() || v.len() > 1024 || v.chars().any(unsafe_char))
        {
            return Err(format!(
                "{key}: 空の値、制御文字、1024 バイトを超える値は使えません"
            ));
        }
        match (key, args) {
            ("kubeprod", [p]) if p == "--clear" => Ok(Self::ResetProduction),
            ("kubeprod", [p]) => Ok(Self::Register(p.clone())),
            ("kubealias", [p]) if p == "--clear" => Ok(Self::ResetAliases),
            ("kubealias", [name, alias]) if alias.len() <= 120 => {
                Ok(Self::Alias(name.clone(), alias.clone()))
            }
            ("kubeshow", [mode]) if mode == "always" || mode == "auto" => {
                Ok(Self::Always(mode == "always"))
            }
            ("kubeprod", _) => Err("usage: kubeprod 'PATTERN' | kubeprod --clear".into()),
            ("kubealias", _) => Err("usage: kubealias CONTEXT NAME | kubealias --clear".into()),
            _ => Err("usage: kubeshow auto|always".into()),
        }
    }
}

impl Preferences {
    pub fn apply(&mut self, change: Directive) -> Result<(), String> {
        match change {
            Directive::Register(p) => {
                if self.production.len() >= 64 && !self.production.contains(&p) {
                    return Err("kubeprod: 最大 64 件です".into());
                }
                self.production.insert(p);
            }
            Directive::Alias(name, alias) => {
                if self.aliases.len() >= 64 && !self.aliases.contains_key(&name) {
                    return Err("kubealias: 最大 64 件です".into());
                }
                self.aliases.insert(name, alias);
            }
            Directive::ResetProduction => self.production.clear(),
            Directive::ResetAliases => self.aliases.clear(),
            Directive::Always(always) => self.always = always,
        }
        Ok(())
    }

    fn label(&self, (name, namespace): (String, String)) -> Option<Label> {
        if name.len() > 1024
            || namespace.len() > 253
            || name.chars().chain(namespace.chars()).any(unsafe_char)
        {
            return None;
        }
        let production = self.production.iter().any(|p| matches_context(p, &name));
        let prefix = if production { "PROD" } else { "k8s" };
        let display = self.aliases.get(&name).unwrap_or(&name);
        Some(Label {
            production,
            text: format!("{prefix} {display} ({namespace})"),
        })
    }
}

// Contexts are not paths. Only '*' is special and it can also match '/'.
// Consume literal spans from left to right without recursive backtracking.
fn matches_context(pattern: &str, name: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(mut tail) = name.strip_prefix(first) else {
        return false;
    };
    let mut spans = rest.split('*');
    let last = spans.next_back().unwrap_or_default();
    for span in spans {
        let Some((_, after)) = tail.split_once(span) else {
            return false;
        };
        tail = after;
    }
    tail.ends_with(last)
}

#[derive(Debug)]
pub struct Label {
    pub text: String,
    pub production: bool,
}

impl Label {
    fn unknown() -> Self {
        Self {
            text: "接続先不明".into(),
            production: false,
        }
    }
}

pub struct View {
    prefs: Preferences,
    cwd: Option<PathBuf>,
    home: Option<String>,
    paths: Option<String>,
    helm_context: Option<String>,
    helm_namespace: Option<String>,
    helm_server: bool,
}

impl View {
    pub fn new(settings: &Settings) -> Self {
        let helm = |key| settings.env.get(key).filter(|s| !s.is_empty());
        Self {
            prefs: settings.kube.clone(),
            cwd: std::env::current_dir().ok(),
            home: settings.env.get("HOME"),
            paths: settings.env.get("KUBECONFIG"),
            helm_context: helm("HELM_KUBECONTEXT"),
            helm_namespace: helm("HELM_NAMESPACE"),
            helm_server: helm("HELM_KUBEAPISERVER").is_some(),
        }
    }

    pub fn prompt(&self) -> Option<Label> {
        if !self.prefs.always && self.prefs.production.is_empty() {
            return None;
        }
        let label = self.query(Overrides::default(), Duration::from_millis(100));
        match label {
            Some(label) if !label.production && !self.prefs.always => None,
            other => Some(other.unwrap_or_else(Label::unknown)),
        }
    }

    pub fn hint(
        &self,
        line: &str,
        aliases: &crate::settings::Aliases,
        functions: &BTreeSet<String>,
        deadline: Instant,
    ) -> Option<Label> {
        let args = input::parse(line, aliases, functions)?;
        let label = args.ok().and_then(|mut args| {
            if args.helm {
                if self.helm_server {
                    return None;
                }
                args.context = args.context.or_else(|| self.helm_context.clone());
                args.namespace = args.namespace.or_else(|| self.helm_namespace.clone());
            }
            self.query(args, deadline.saturating_duration_since(Instant::now()))
        });
        Some(label.unwrap_or_else(Label::unknown))
    }

    fn files(&self, args: &Overrides) -> Option<Vec<PathBuf>> {
        let paths = if let Some(path) = &args.file {
            vec![PathBuf::from(path)]
        } else if let Some(value) = args
            .kubeconfig
            .as_ref()
            .or(self.paths.as_ref())
            .filter(|p| !p.is_empty())
        {
            if value.len() > 16384 {
                return None;
            }
            std::env::split_paths(value)
                .filter(|p| !p.as_os_str().is_empty())
                .take(17)
                .collect()
        } else {
            let home = self.home.as_ref().filter(|v| !v.is_empty())?;
            vec![PathBuf::from(home).join(".kube/config")]
        };
        if paths.is_empty() || paths.len() > 16 {
            return None;
        }
        let mut resolved = Vec::new();
        for path in paths {
            let path = if path.is_absolute() {
                path
            } else {
                self.cwd.as_ref()?.join(path)
            };
            if !resolved.contains(&path) {
                resolved.push(path);
            }
        }
        Some(resolved)
    }

    fn query(&self, args: Overrides, budget: Duration) -> Option<Label> {
        if budget.is_zero() {
            return None;
        }
        let deadline = Instant::now() + budget;
        let paths = self.files(&args)?;
        let (reply, rx) = mpsc::channel();
        let request = Request {
            paths,
            args,
            deadline,
            reply,
        };
        READER.with(|reader| reader.as_ref()?.try_send(request).ok())?;
        let target = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()??;
        self.prefs.label(target)
    }
}

struct Request {
    paths: Vec<PathBuf>,
    args: Overrides,
    deadline: Instant,
    reply: mpsc::Sender<Option<(String, String)>>,
}

// A stalled mount cannot spawn an unbounded number of workers. Reuse the
// same cache for prompt and hint on the REPL thread, with one pending slot.
thread_local! {
    static READER: Option<mpsc::SyncSender<Request>> = start_reader();
}

fn start_reader() -> Option<mpsc::SyncSender<Request>> {
    let (tx, rx) = mpsc::sync_channel::<Request>(1);
    std::thread::Builder::new()
        .name("kubeconfig".into())
        .spawn(move || {
            let mut cache = config::Cache::default();
            for Request {
                paths,
                args,
                deadline,
                reply,
            } in rx
            {
                if Instant::now() >= deadline {
                    continue;
                }
                let target = cache
                    .refresh(&paths, args.file.is_some())
                    .and_then(|config| {
                        config.resolve(args.context.as_deref(), args.namespace.as_deref())
                    });
                let _ = reply.send(target);
            }
        })
        .ok()?;
    Some(tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_is_explicit_and_precedes_aliasing() {
        let mut prefs = Preferences::default();
        let target = || ("prod-west".to_owned(), "apps".to_owned());
        assert!(!prefs.label(target()).unwrap().production);
        prefs.apply(Directive::Register("prod-*".into())).unwrap();
        prefs
            .apply(Directive::Alias("prod-west".into(), "west".into()))
            .unwrap();
        assert_eq!(prefs.label(target()).unwrap().text, "PROD west (apps)");
        prefs.apply(Directive::ResetProduction).unwrap();
        assert_eq!(prefs.label(target()).unwrap().text, "k8s west (apps)");
        assert!(matches_context("*/prod-*-?", "arn/a/prod-west-?"));
        assert!(!matches_context("prod-*", "not-prod-a"));
        assert!(!matches_context("aa*aa", "aaa"));
        assert!(matches_context("**", "東京"));
    }
}
