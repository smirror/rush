//! Tab でのみ、既知のローカルマウント上のディレクトリを浅く調べる。
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

/// mount table は探索ごとに読み直す。ネットワークや自動マウントに
/// stat で問い合わせない。判定不能時は固定候補だけにする。
#[cfg(target_os = "macos")]
fn mounts() -> Vec<(PathBuf, bool)> {
    use nix::libc::{self, statfs};
    use std::{
        ffi::{CStr, OsStr},
        os::unix::ffi::OsStrExt,
    };
    let mut buf = Vec::<statfs>::with_capacity(512);
    // SAFETY: getfsstat は確保した領域に最大容量まで構造体を書き込む。
    // MNT_NOWAIT はマウントごとの再問い合わせを行わない。
    unsafe {
        let n = libc::getfsstat(
            buf.as_mut_ptr(),
            (buf.capacity() * size_of::<statfs>()) as i32,
            libc::MNT_NOWAIT,
        );
        if n <= 0 || n as usize >= buf.capacity() {
            return vec![];
        }
        buf.set_len(n as usize);
        buf.iter()
            .map(|m| {
                let path = CStr::from_ptr(m.f_mntonname.as_ptr()).to_bytes();
                let kind = CStr::from_ptr(m.f_fstypename.as_ptr()).to_bytes();
                (
                    PathBuf::from(OsStr::from_bytes(path)),
                    m.f_flags & libc::MNT_LOCAL as u32 != 0
                        && matches!(kind, b"apfs" | b"hfs" | b"tmpfs"),
                )
            })
            .collect()
    }
}

#[cfg(target_os = "linux")]
fn mounts() -> Vec<(PathBuf, bool)> {
    use std::io::Read;
    let Ok(file) = fs::File::open("/proc/self/mountinfo") else {
        return vec![];
    };
    let mut text = String::new();
    if file.take(262145).read_to_string(&mut text).is_err() || text.len() > 262144 {
        return vec![];
    }
    text.lines()
        .map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let path = left
                .split_whitespace()
                .nth(4)?
                .replace("\\040", " ")
                .replace("\\011", "\t")
                .replace("\\012", "\n")
                .replace("\\134", "\\");
            Some((
                PathBuf::from(path),
                matches!(
                    right.split_whitespace().next()?,
                    "ext2" | "ext3" | "ext4" | "btrfs" | "xfs" | "tmpfs" | "overlay" | "zfs"
                ),
            ))
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn mounts() -> Vec<(PathBuf, bool)> {
    vec![]
}

struct Search {
    mounts: Vec<(PathBuf, bool)>,
    start: Instant,
    remaining: usize,
}
impl Search {
    fn allowed(&self, path: &Path) -> bool {
        // ローカルの許可には厳密な一致が必要。非ローカルの境界は
        // 大小文字が異なる場合にも拒否する。Unicode の正規化や case fold
        // が必要な成分は、同じ名前かもしれないものとして安全側に倒す。
        if !path.is_absolute()
            || !self
                .mounts
                .iter()
                .any(|(root, local)| *local && path.starts_with(root))
        {
            return false;
        }
        self.mounts
            .iter()
            .filter(|(_, local)| !*local)
            .all(|(root, _)| {
                let mut parts = path.components();
                !root.components().all(|part| {
                    let Some(candidate) = parts.next() else {
                        return false;
                    };
                    let a = part.as_os_str().as_encoded_bytes();
                    let b = candidate.as_os_str().as_encoded_bytes();
                    !a.is_ascii() || !b.is_ascii() || a.eq_ignore_ascii_case(b)
                })
            })
    }
    fn expired(&self) -> bool {
        self.remaining == 0 || self.start.elapsed() > Duration::from_millis(30)
    }
    fn local_path(&self, absolute: &Path, depth: usize) -> Option<PathBuf> {
        self.checked_path(absolute, depth).ok()
    }
    fn checked_path(&self, absolute: &Path, depth: usize) -> std::io::Result<PathBuf> {
        use std::io::ErrorKind::PermissionDenied;
        if depth > 8 || !absolute.is_absolute() {
            return Err(PermissionDenied.into());
        }
        let mut path = PathBuf::from("/");
        let mut parts = absolute.components();
        while let Some(part) = parts.next() {
            match part {
                Component::Normal(name) => {
                    path.push(name);
                    if self.expired() || !self.allowed(&path) {
                        return Err(PermissionDenied.into());
                    }
                    if fs::symlink_metadata(&path)?.is_symlink() {
                        let mut target = path
                            .parent()
                            .ok_or(PermissionDenied)?
                            .join(fs::read_link(&path)?);
                        if !parts.as_path().as_os_str().is_empty() {
                            target.push(parts.as_path());
                        }
                        return self.checked_path(&target, depth + 1);
                    }
                }
                Component::ParentDir => {
                    // Only collapse `..` if the OS can traverse it. The previous
                    // component may be a file or lack search permission.
                    if self.expired() || !self.allowed(&path) {
                        return Err(PermissionDenied.into());
                    }
                    fs::symlink_metadata(path.join(".."))?;
                    path.pop();
                }
                _ => (),
            }
        }
        self.allowed(&path)
            .then_some(path)
            .ok_or(PermissionDenied.into())
    }
    fn list(
        &mut self,
        dir: &Path,
        prefix: &str,
        command: bool,
        dirs_only: bool,
        results: &mut BTreeSet<String>,
    ) {
        let Ok(cwd) = std::env::current_dir() else {
            return;
        };
        let Some(dir) = self.local_path(&cwd.join(dir), 0) else {
            return;
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.take(4096) {
            if self.expired() || results.len() >= 100 {
                break;
            }
            self.remaining -= 1;
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !matches_name(&name, prefix)
                || name.chars().any(char::is_control)
                || (name.starts_with('.') && !prefix.starts_with('.'))
                || !self.allowed(&entry.path())
            {
                continue;
            }
            // Use the directory record for ordinary files. file_type can fall
            // back to lstat, so the mount boundary check must stay above it.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let is_dir = if kind.is_symlink() || command {
                let path = if kind.is_symlink() {
                    let Some(target) = self.local_path(&entry.path(), 0) else {
                        continue;
                    };
                    target
                } else {
                    entry.path()
                };
                let Ok(meta) = fs::symlink_metadata(path) else {
                    continue;
                };
                if meta.is_symlink()
                    || (command && (!meta.is_file() || meta.permissions().mode() & 0o111 == 0))
                {
                    continue;
                }
                meta.is_dir()
            } else {
                kind.is_dir()
            };
            if dirs_only && !is_dir {
                continue;
            }
            results.insert(if is_dir { format!("{name}/") } else { name });
        }
    }
}

// Share the same mount and symlink policy with configuration refreshes.
// Distinguish missing files (allowed in a list) from untrusted paths.
pub(crate) fn local_resolver() -> impl Fn(&Path) -> std::io::Result<PathBuf> {
    let check = Search {
        start: Instant::now(),
        remaining: 1,
        mounts: mounts(),
    };
    move |path| check.checked_path(path, 0)
}

// A leading comma in the final path component opts into subsequence
// matching on Tab. No second filesystem scan on a prefix miss.
fn score(name: &str, query: &str) -> Option<(bool, usize, usize)> {
    if query.is_empty() {
        return None;
    }
    let mut chars = name.char_indices();
    let mut end = 0;
    for wanted in query.chars() {
        let (i, c) = chars.find(|(_, c)| c.eq_ignore_ascii_case(&wanted))?;
        end = i + c.len_utf8();
    }
    Some((!name.starts_with(query), end, name.len()))
}

pub fn matches_name(name: &str, prefix: &str) -> bool {
    match prefix.strip_prefix(',') {
        Some(query) => score(name, query).is_some(),
        None => name.starts_with(prefix),
    }
}

pub fn rank(prefix: &str, names: &mut Vec<String>) {
    let leaf = prefix.rsplit('/').next().unwrap_or_default();
    if let Some(query) = leaf.strip_prefix(',') {
        names.sort_by_cached_key(|name| {
            let part = name
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default();
            score(part, query).unwrap_or((true, usize::MAX, usize::MAX))
        });
        names.truncate(100);
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::new();
    // Quote for both grammars: the statement layer recognizes parentheses
    // and block delimiters before the pipeline parser consumes backslashes.
    for c in text.chars() {
        if c.is_whitespace() || "\\\"'|&;<>$@*?[](){}#".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    // Statement parsing trims trailing whitespace before tokenization.
    if text.ends_with(char::is_whitespace) {
        escaped.push_str("''");
    }
    escaped
}

pub enum Position<'a> {
    Command,
    Redirect,
    Argument {
        home: Option<&'a str>,
        dirs_only: bool,
    },
}

pub fn candidates(path: &str, prefix: &str, position: Position<'_>, start: Instant) -> Vec<String> {
    if prefix.is_empty() || prefix.contains(['\'', '"', '\\']) {
        return vec![];
    }
    let mut search = Search {
        mounts: mounts(),
        start,
        remaining: 8192,
    };
    let mut names = BTreeSet::new();
    let (base, part) = prefix.split_at(prefix.rfind('/').map_or(0, |i| i + 1));
    // Keep the typed prefix in the editor. Only the search root changes, and
    // it must pass the same mount, symlink and time checks as any other path.
    let (command, dirs_only, home_dir) = match position {
        Position::Command => (true, false, None),
        Position::Redirect => (false, false, None),
        Position::Argument { home, dirs_only } => {
            let dir = if let Some(rest) = base.strip_prefix("~/") {
                let Some(home) = home.filter(|s| !s.is_empty()) else {
                    return vec![];
                };
                // A second slash in `~//sub/` must not replace HOME with `/`.
                Some(Path::new(home).join(rest.trim_start_matches('/')))
            } else {
                None
            };
            (false, dirs_only, dir)
        }
    };
    if command && base.is_empty() {
        for dir in std::env::split_paths(path).take(32) {
            if search.expired() {
                break;
            }
            search.list(&dir, part, true, false, &mut names);
        }
    } else {
        let dir = home_dir.as_deref().unwrap_or_else(|| Path::new(base));
        search.list(dir, part, false, dirs_only, &mut names);
    }
    names
        .into_iter()
        .map(|s| {
            let path = format!("{base}{s}");
            // Preserve the operand even if the following editor text is a
            // redirect: bare `2` next to `>` or `>>` selects stderr.
            // Protect a local filename `~`, but not an explicitly typed `~/`.
            if !command
                && (path.starts_with('-')
                    || path == "2"
                    || (home_dir.is_none() && crate::parser::home_prefix(&path)))
            {
                escape(&format!("./{path}"))
            } else {
                escape(&path)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nonlocal_boundaries_are_deny_first() {
        let search = Search {
            mounts: vec![
                ("/".into(), true),
                ("/Volumes/Share".into(), false),
                ("/Volumes/Share/local".into(), true),
                ("/Volumes/Café".into(), false),
            ],
            start: Instant::now(),
            remaining: 100,
        };
        for name in [
            "/Volumes/Share",
            "/volumes/Share/sub",
            "/VOLUMES/sHaRe/local",
            "/Volumes/Share/local",
            "/volumes/Cafe\u{301}/path",
        ] {
            assert!(!search.allowed(Path::new(name)), "{name}");
        }
        for name in ["/Volumes", "/Users/Share", "/Users/test", "/tmp"] {
            assert!(search.allowed(Path::new(name)), "{name}");
        }
        assert!(
            !Search {
                mounts: vec![],
                ..search
            }
            .allowed(Path::new("/"))
        );
    }

    #[test]
    fn completed_names_survive_both_expression_and_redirect_parsing() {
        for name in [
            "victim).text()",
            "a(b)",
            "file {",
            "a ) | cat",
            "trailing ",
            "x\\).json()",
            "@name",
            "2>log",
            "猫'\"犬",
        ] {
            let escaped = escape(name);
            let text = format!("printf data >{escaped}).text()");
            let (line, suffix) = crate::language::command_expr(&text, &|_| false).unwrap();
            assert_eq!(suffix, ".text()", "{name}");
            let cmd = crate::parser::parse(line)
                .unwrap()
                .remove(0)
                .resolve(true, Ok)
                .unwrap()
                .commands
                .remove(0);
            assert_eq!(
                cmd.redirects,
                [crate::parser::Redirect::Output {
                    path: name.into(),
                    append: false,
                    stderr: false
                }]
            );
        }
    }

    #[test]
    fn fuzzy_order_and_prefix_isolation() {
        let mut names = vec![
            "dir/something-more".into(),
            "dir/some".into(),
            "dir/smoke".into(),
        ];
        rank("dir/,sm", &mut names);
        assert_eq!(names, ["dir/smoke", "dir/some", "dir/something-more"]);
        assert!(matches_name("Some More", ",sm"));
        assert!(matches_name("猫の写真", ",猫写"));
        assert!(!matches_name("Some More", "sm"));
        assert!(!matches_name("abc", ",ca"));
        assert!(!matches_name("abc", ","));
    }

    #[test]
    fn home_completion_preserves_the_typed_root_and_directory_filter() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home *?[x]");
        fs::create_dir_all(home.join("nested/subdir")).unwrap();
        fs::write(home.join("nested/sample"), b"").unwrap();
        let complete = |prefix, dirs_only| {
            candidates(
                "",
                prefix,
                Position::Argument {
                    home: home.to_str(),
                    dirs_only,
                },
                Instant::now(),
            )
        };
        assert_eq!(complete("~//nested/s", true), ["~//nested/subdir/"]);
        assert_eq!(complete("~/nested/,smp", false), ["~/nested/sample"]);
        assert!(complete("~/nested/sample/../s", false).is_empty());
    }

    #[test]
    fn home_completion_requires_search_permission_before_parent_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let locked = tmp.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(tmp.path().join("visible"), b"").unwrap();
        let home = locked.join("..");
        let complete = || {
            candidates(
                "",
                "~/vis",
                Position::Argument {
                    home: home.to_str(),
                    dirs_only: false,
                },
                Instant::now(),
            )
        };
        assert_eq!(complete(), ["~/visible"]);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
        // Privileged test runners may still traverse the directory.
        if !home.is_dir() {
            assert!(complete().is_empty());
        }
    }

    #[test]
    fn directory_records_respect_the_budget_and_candidate_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        for i in 0..105 {
            fs::write(base.join(format!("x{i}")), b"").unwrap();
        }
        let mut search = Search {
            mounts: vec![("/".into(), true)],
            start: Instant::now(),
            remaining: 3,
        };
        for (limit, expected) in [(3, 3), (200, 100)] {
            search.remaining = limit;
            search.start = Instant::now();
            let mut names = BTreeSet::new();
            search.list(&base, "x", false, false, &mut names);
            assert_eq!(names.len(), expected);
            assert_eq!(search.remaining, limit - expected);
        }
        assert_eq!(escape("a b|c"), r"a\ b\|c");
    }

    #[test]
    fn differently_cased_mount_and_symlink_do_not_enumerate() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let mut search = Search {
            mounts: vec![("/".into(), true), (base.join("Share"), false)],
            start: Instant::now(),
            remaining: 100,
        };
        let actual = base.join("sHARE");
        fs::create_dir(&actual).unwrap();
        fs::write(actual.join("private"), b"").unwrap();
        let link = base.join("link");
        std::os::unix::fs::symlink(&actual, &link).unwrap();
        let mut found = BTreeSet::new();
        for dir in [&actual, &link] {
            search.list(dir, "p", false, false, &mut found);
        }
        assert!(found.is_empty());
        assert_eq!(search.remaining, 100);
        search.mounts.pop();
        search.start = Instant::now();
        search.list(&link, "p", false, false, &mut found);
        assert!(found.contains("private"));
    }
}
