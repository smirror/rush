//! Opt-in interactive prompt. Filesystem data is sampled once per evaluation;
//! rendering is pure and the editor only sees the final input marker.
use crate::{
    navigation::{GitInfo, git_info, unsafe_char},
    settings::Settings,
};
use nix::sys::signal::Signal;
use nix::unistd::{AccessFlags, access};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Default)]
pub struct Outcome {
    pub elapsed: Duration,
    pub jobs: usize,
    pub stopped: usize,
    pub status: i32,
    pub launch_failed: bool,
    pub signal: Option<Signal>,
    pub kube: Option<crate::kube::Label>,
}

fn hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: buf is writable for the supplied length. Reject truncated names.
    if unsafe { nix::libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0)?;
    String::from_utf8(buf[..end].to_vec()).ok()
}

#[derive(Default)]
pub struct Snapshot {
    cwd: PathBuf,
    home: Option<PathBuf>,
    identity: String,
    container: bool,
    ascii: bool,
    locked: bool,
    git: Option<GitInfo>,
    package: Option<String>,
    rust: Option<String>,
    color: bool,
}

impl Snapshot {
    fn context(get: impl Fn(&str) -> Option<String>, root: bool) -> Self {
        let value = |name: &str| get(name).filter(|v| !v.is_empty());
        let present = |name: &str| value(name).is_some();
        let ssh = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
            .into_iter()
            .any(present);
        // Avoid account database lookups: NSS may contact a remote server.
        let clean = |s: String| {
            (!s.is_empty() && s.len() <= 255 && !s.chars().any(unsafe_char)).then_some(s)
        };
        let login = value("LOGNAME").and_then(clean);
        let mut identity = if root {
            "root".into()
        } else {
            value("USER")
                .and_then(clean)
                .or_else(|| login.clone())
                .filter(|u| u != "root")
                .filter(|u| ssh || login.as_ref().is_some_and(|l| l != u))
                .unwrap_or_default()
        };
        if ssh
            && let Some(host) = value("HOSTNAME")
                .or_else(|| value("HOST"))
                .or_else(hostname)
                .and_then(clean)
        {
            if !identity.is_empty() {
                identity.push('@');
            }
            identity.push_str(&host);
        }
        let dumb = value("TERM").as_deref() == Some("dumb");
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().find_map(value);
        let ascii = dumb
            || locale.is_some_and(|l| {
                let l = l.to_ascii_lowercase();
                !l.contains("utf-8") && !l.contains("utf8")
            });
        Self {
            identity,
            container: present("container") || present("CONTAINER"),
            ascii,
            color: !dumb && get("NO_COLOR").is_none(),
            ..Self::default()
        }
    }

    pub fn collect(settings: &Settings) -> Self {
        static BUSY: AtomicBool = AtomicBool::new(false);
        Self::collect_with(settings, &BUSY)
    }

    fn collect_with(settings: &Settings, busy: &'static AtomicBool) -> Self {
        let env = &settings.env;
        let home = env
            .get("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        // The location is primary, not a result of the optional probe. Keep it
        // current even if an earlier probe is stuck in a filesystem lookup.
        let mut info = Self {
            cwd: std::env::current_dir().unwrap_or_default(),
            home,
            // SAFETY: geteuid has no arguments or preconditions.
            ..Self::context(|name| env.get(name), unsafe { nix::libc::geteuid() } == 0)
        };
        // O_NONBLOCK doesn't bound metadata lookups (e.g. on a stalled mount).
        // Leave at most one worker outstanding, never queue stale probes.
        if info.cwd.as_os_str().is_empty() || busy.swap(true, Ordering::Acquire) {
            return info;
        }
        let cwd = info.cwd.clone();
        let rustup = env
            .get("RUSTUP_HOME")
            .map(PathBuf::from)
            .or_else(|| info.home.as_ref().map(|h| h.join(".rustup")));
        let toolchain = env.get("RUSTUP_TOOLCHAIN");
        let path = env.get("PATH");
        let git = settings.git_prompt;
        let home = info.home.clone();
        enum Part {
            Container,
            Home(PathBuf),
            Locked(bool),
            Package(String),
            Rust(String),
            Git(GitInfo),
        }
        let container = info.container;
        let deadline = Instant::now() + Duration::from_millis(450);
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::Builder::new().spawn(move || {
            let probe = || -> Option<()> {
                if !container
                    && [
                        "/.dockerenv",
                        "/run/.containerenv",
                        "/run/systemd/container",
                    ]
                    .iter()
                    .any(|p| Path::new(p).symlink_metadata().is_ok_and(|m| m.is_file()))
                {
                    tx.send(Part::Container).ok()?;
                }
                // current_dir() returns the physical path. HOME can use an
                // alias such as /var on macOS, even for the same directory.
                if let Some(home) = home
                    && !cwd.starts_with(&home)
                    && let Ok(real) = home.canonicalize()
                {
                    tx.send(Part::Home(real)).ok()?;
                }
                let locked = matches!(
                    access(&cwd, AccessFlags::W_OK),
                    Err(nix::errno::Errno::EACCES | nix::errno::Errno::EROFS)
                );
                tx.send(Part::Locked(locked)).ok()?;
                if let Some(text) = read(&cwd.join("Cargo.toml"), 65536) {
                    if let Some(version) = package_version(&text) {
                        tx.send(Part::Package(version.into())).ok()?;
                    }
                    if let (Some(root), Some(path)) = (rustup, path)
                        && let Some(version) =
                            rust_version(&cwd, &root, toolchain.as_deref(), &path)
                    {
                        tx.send(Part::Rust(version)).ok()?;
                    }
                }
                if git
                    && Instant::now() < deadline
                    && let Some(data) = git_info(&cwd)
                {
                    tx.send(Part::Git(data)).ok()?;
                }
                Some(())
            };
            probe();
            busy.store(false, Ordering::Release);
        });
        if worker.is_err() {
            busy.store(false, Ordering::Release);
            return info;
        }
        while let Ok(part) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            match part {
                Part::Container => info.container = true,
                Part::Home(real) => info.home = Some(real),
                Part::Locked(locked) => info.locked = locked,
                Part::Package(v) => info.package = Some(v),
                Part::Rust(v) => info.rust = Some(v),
                Part::Git(data) => info.git = Some(data),
            }
        }
        info
    }

    fn directory(&self) -> String {
        let cwd = &self.cwd;
        if cwd.as_os_str().is_empty() {
            return "?".into();
        }
        let home = self.home.as_deref();
        if home == Some(cwd) {
            return "~".into();
        }
        let path = if let Some(parent) = self
            .git
            .as_ref()
            .and_then(|g| g.root.as_ref())
            .and_then(|root| root.parent())
        {
            cwd.strip_prefix(parent).unwrap_or(cwd).to_owned()
        } else if let Some(relative) = home.and_then(|h| cwd.strip_prefix(h).ok()) {
            Path::new("~").join(relative)
        } else {
            cwd.clone()
        };
        let skip = path.iter().count().saturating_sub(3);
        let tail: PathBuf = path.iter().skip(skip).collect();
        tail.to_string_lossy().replace(unsafe_char, "�")
    }

    fn paint(&self, color: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[1;{color}m{text}\x1b[0m")
        } else {
            text.into()
        }
    }

    pub fn render(&self, columns: usize, outcome: Outcome) -> (String, String) {
        let Outcome {
            elapsed,
            jobs,
            stopped,
            status,
            launch_failed,
            signal,
            kube,
        } = outcome;
        let ok = status == 0;
        // Leave the rightmost cell unused, except when PROD itself must wrap.
        let width = columns.saturating_sub(1);
        let mut left = width;
        let mut header = String::new();
        if let Some(k) = &kube
            && k.production
        {
            header = self.paint("31", &k.text);
            left = left.saturating_sub(k.text.width());
        }
        let mut push = |text: &str, color: &str, reserve: usize| {
            let size = text.width() + usize::from(!header.is_empty());
            if text.is_empty() || size + reserve > left {
                return false;
            }
            if !header.is_empty() {
                header.push(' ');
            }
            header.push_str(&self.paint(color, text));
            left -= size;
            true
        };
        if !ok {
            let cross = if self.ascii { "!" } else { "✘" };
            let short = format!("{cross} {status}");
            let reason = match (signal, launch_failed, status) {
                (Some(sig), _, _) => Some(format!("{sig:?}")),
                (None, true, 127) => Some("command not found".into()),
                (None, true, 126) => Some("cannot execute".into()),
                _ => None,
            };
            if !reason.is_some_and(|why| push(&format!("{short} {why}"), "31", 0))
                && !push(&short, "31", 0)
            {
                push(&status.to_string(), "31", 0);
            }
        }
        // Leave a separator and at least three cells for the directory.
        const CWD_SPACE: usize = 4;
        push(&self.identity, "33", CWD_SPACE);
        if self.container {
            push("[container]", "33", CWD_SPACE);
        }
        if let Some(k) = &kube
            && !k.production
        {
            push(&k.text, "33", CWD_SPACE);
        }
        let directory = self.directory();
        let mut location = directory.as_str();
        let mut available = left.saturating_sub(usize::from(!header.is_empty()));
        let lock = if self.ascii { " [locked]" } else { " 🔒" };
        let show_lock = self.locked && available >= lock.width() + 2;
        if show_lock {
            available -= lock.width();
        }
        while location.width() > available {
            let Some((_, tail)) = location.split_once('/') else {
                break;
            };
            location = tail;
        }
        let location = clip(location, available);
        if !location.is_empty() {
            if !header.is_empty() {
                header.push(' ');
            }
            header.push_str(&self.paint("36", location));
        }
        if show_lock {
            header.push_str(&self.paint("31", lock));
        }
        left = available - location.width();
        let time = (elapsed.as_secs() >= 2)
            .then(|| format!("{}s", elapsed.as_secs()))
            .filter(|s| " took ".len() + s.len() <= left);
        if let Some(t) = &time {
            left -= " took ".len() + t.len();
        }
        if let Some(git) = &self.git {
            let prefix = if self.ascii { " on " } else { " on  " };
            let available = left.saturating_sub(prefix.width());
            let truncated = git.branch.width() > available;
            let branch = clip(
                &git.branch,
                available.saturating_sub(usize::from(truncated)),
            );
            if branch.width() > 0 {
                header.push_str(prefix);
                let suffix = if !truncated {
                    ""
                } else if self.ascii {
                    "~"
                } else {
                    "…"
                };
                header.push_str(&self.paint("35", &format!("{branch}{suffix}")));
                left -= prefix.width() + branch.width() + suffix.width();
                let marks = format!(" [{}]", git.marks);
                if !git.marks.is_empty() && marks.width() <= left {
                    header.push_str(&self.paint("31", &marks));
                    left -= marks.width();
                }
            }
        }
        let mut append = |prefix: &str, color: &str, value: String| {
            let size = prefix.width() + value.width();
            if size <= left {
                header.push_str(prefix);
                header.push_str(&self.paint(color, &value));
                left -= size;
            }
        };
        if let Some(v) = &self.package {
            let icon = if self.ascii { "" } else { "📦 " };
            append(" is ", "38;5;208", format!("{icon}v{v}"));
        }
        if let Some(v) = &self.rust {
            let icon = if self.ascii { "rust " } else { "🦀 " };
            append(" via ", "31", format!("{icon}v{v}"));
        }
        if let Some(time) = time {
            header.push_str(" took ");
            header.push_str(&self.paint("33", &time));
        }
        let marker = if ok || self.color {
            if self.ascii { ">" } else { "❯" }
        } else if width < 4 {
            "!"
        } else if self.ascii {
            "! >"
        } else {
            "! ❯"
        };
        let mut input = self.paint(if ok { "32" } else { "31" }, marker);
        input.push(' ');
        if jobs > 0 {
            let mut count = if self.ascii {
                format!("jobs:{jobs}")
            } else if jobs == 1 {
                "✦".into()
            } else {
                format!("✦{jobs}")
            };
            if stopped > 0 {
                count.push_str(&format!(" stopped:{stopped}"));
            }
            if count.width() + marker.width() + 2 <= width {
                input = format!("{} {input}", self.paint("34", &count));
            }
        }
        (header, input)
    }
}

// Scalar widths give a cheap conservative cut for most emoji sequences.
// Recheck the prefix as a string (notably variation selectors can widen it).
fn clip(text: &str, width: usize) -> &str {
    if text.width() <= width {
        return text;
    }
    let mut left = width;
    let mut end = text.len();
    for (i, c) in text.char_indices() {
        let size = c.width().unwrap_or(0);
        if size > left {
            end = i;
            break;
        }
        left -= size;
    }
    let prefix = &text[..end];
    if prefix.width() > width { "" } else { prefix }
}

pub(crate) fn read(path: &Path, limit: u64) -> Option<String> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOFOLLOW | nix::libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= limit).then_some(text)
}

// Intentionally a small subset of TOML, not Cargo resolution. Only accept
// literal single-line strings in the requested table, never inherited values.
fn field<'a>(text: &'a str, table: &str, key: &str) -> Option<&'a str> {
    let mut active = table.is_empty();
    for line in text.lines() {
        let line = line.split('#').next()?.trim();
        if line.contains("\"\"\"") || line.contains("'''") {
            return None;
        }
        if line.starts_with('[') {
            active = line == table;
        }
        if active
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            let value = value.trim();
            let quote = value.chars().next()?;
            if !matches!(quote, '\'' | '"') {
                return None;
            }
            return value.strip_prefix(quote)?.strip_suffix(quote);
        }
    }
    None
}

fn version(value: &str) -> Option<&str> {
    let core = value.split(['-', '+']).next()?;
    (value.len() <= 96
        && core.split('.').count() == 3
        && core.split('.').all(|n| n.parse::<u64>().is_ok())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b)))
    .then_some(value)
}

fn package_version(text: &str) -> Option<&str> {
    version(field(text, "[package]", "version")?)
}

// Match the first executable rustc, not merely any later rustup proxy.
// Compare file identity so both symlinks and hardlinks work without running
// anything from PATH. Unknown lookup errors and long searches fail closed.
fn selected_rustc(cwd: &Path, path: &str, selected: &Path) -> Option<()> {
    let identity = |path: &Path| {
        let meta = path.metadata().ok()?;
        meta.is_file().then_some((meta.dev(), meta.ino()))
    };
    let installed = identity(selected)?;
    access(selected, AccessFlags::X_OK).ok()?;
    for entry in std::env::split_paths(path).take(128) {
        let candidate = cwd.join(entry).join("rustc");
        match access(&candidate, AccessFlags::X_OK) {
            Err(
                nix::errno::Errno::ENOENT | nix::errno::Errno::ENOTDIR | nix::errno::Errno::EACCES,
            ) => continue,
            Err(_) => return None,
            Ok(()) => (),
        }
        let found = identity(&candidate)?;
        return (found == installed
            || Some(found) == identity(&candidate.with_file_name("rustup"))
            || candidate.canonicalize().ok()?.file_name()? == "rustup")
            .then_some(());
    }
    None
}

// Never execute rustup/rustc. Only trust a named, installed local toolchain.
// Don't guess which directory override rustup would resolve.
fn rust_version(cwd: &Path, root: &Path, explicit: Option<&str>, path: &str) -> Option<String> {
    if !root.is_absolute() {
        return None;
    }
    let settings;
    let name = if let Some(name) = explicit {
        name
    } else {
        for dir in cwd.ancestors() {
            for file in ["rust-toolchain", "rust-toolchain.toml"] {
                match dir.join(file).symlink_metadata() {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    _ => return None,
                }
            }
        }
        settings = read(&root.join("settings.toml"), 16384)?;
        if settings
            .lines()
            .skip_while(|l| l.trim() != "[overrides]")
            .skip(1)
            .any(|l| !l.trim().is_empty())
        {
            return None;
        }
        field(&settings, "", "default_toolchain")?
    };
    if name.is_empty()
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return None;
    }
    let dir = root.join("toolchains").join(name);
    if !dir.symlink_metadata().ok()?.is_dir()
        || !dir.join("bin/rustc").symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    selected_rustc(cwd, path, &dir.join("bin/rustc"))?;
    let manifest = read(
        &dir.join("lib/rustlib/multirust-channel-manifest.toml"),
        2 * 1024 * 1024,
    )?;
    // Skip the large generated target and component tables preceding rustc.
    let section = manifest
        .strip_prefix("[pkg.rustc]\n")
        .or_else(|| manifest.split_once("\n[pkg.rustc]\n").map(|(_, rest)| rest))?;
    let rustc = field(section, "", "version")?;
    version(rustc.split_whitespace().next()?).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn demo() -> Snapshot {
        Snapshot {
            cwd: "/home/work/demo".into(),
            home: Some("/home".into()),
            git: Some(GitInfo {
                root: Some("/home/work/demo".into()),
                branch: "main".into(),
                marks: "!?".into(),
            }),
            package: Some("0.2.0".into()),
            rust: Some("1.101.0".into()),
            ..Snapshot::default()
        }
    }

    fn outcome(ms: u64, jobs: usize, status: i32) -> Outcome {
        Outcome {
            elapsed: Duration::from_millis(ms),
            jobs,
            status,
            ..Outcome::default()
        }
    }

    fn context(vars: &[(&str, &str)], root: bool) -> Snapshot {
        Snapshot::context(
            |key| {
                vars.iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.to_string())
            },
            root,
        )
    }

    #[test]
    fn location_context() {
        let normal = [("USER", "dev"), ("LOGNAME", "dev"), ("HOSTNAME", "local")];
        assert_eq!(context(&normal, false).identity, "");
        assert_eq!(context(&normal, true).identity, "root");
        assert_eq!(
            context(&[("USER", "dev"), ("LOGNAME", "other")], false).identity,
            "dev"
        );
        let ssh = [
            ("SSH_CONNECTION", "1"),
            ("HOSTNAME", "web01"),
            ("USER", "deploy"),
            ("container", "podman"),
            ("NO_COLOR", "1"),
        ];
        assert_eq!(context(&ssh, true).identity, "root@web01");
        let mut info = context(&ssh, false);
        info.cwd = "/app".into();
        info.locked = true;
        assert_eq!(
            info.render(80, Outcome::default()).0,
            "deploy@web01 [container] /app 🔒"
        );
        assert_eq!(
            context(
                &[("SSH_TTY", "1"), ("HOSTNAME", "bad\x1b"), ("USER", "bad\n")],
                false
            )
            .identity,
            ""
        );
    }

    #[test]
    fn only_effective_root_gets_root_identity() {
        for key in ["USER", "LOGNAME"] {
            let vars = [(key, "root"), ("SSH_TTY", "1"), ("HOSTNAME", "web")];
            assert_eq!(context(&vars, false).identity, "web");
            assert_eq!(context(&vars, true).identity, "root@web");
        }
        assert_eq!(
            context(&[("USER", "root"), ("LOGNAME", "dev")], false).identity,
            ""
        );
    }

    #[test]
    fn launch_failure_is_not_an_explicit_exit() {
        let mut info = Snapshot {
            cwd: "/app".into(),
            ..Snapshot::default()
        };
        for (status, reason) in [(126, "cannot execute"), (127, "command not found")] {
            let failed = || Outcome {
                launch_failed: true,
                ..outcome(0, 1, status)
            };
            assert_eq!(
                info.render(80, outcome(0, 1, status)).0,
                format!("✘ {status} /app")
            );
            assert_eq!(
                info.render(80, failed()),
                (format!("✘ {status} {reason} /app"), "✦ ! ❯ ".into())
            );
            assert_eq!(info.render(13, failed()).0, format!("✘ {status} /app"));
            info.color = true;
            let (header, input) = info.render(80, failed());
            assert!(header.starts_with(&format!("\x1b[1;31m✘ {status} {reason}\x1b[0m ")));
            assert_eq!(input, "\x1b[1;34m✦\x1b[0m \x1b[1;31m❯\x1b[0m ");
            info.color = false;
        }
    }

    #[test]
    fn optional_context_leaves_room_for_directory() {
        let mut info = Snapshot {
            cwd: "/app".into(),
            home: Some("/app".into()),
            container: true,
            ..Snapshot::default()
        };
        assert_eq!(info.render(13, Outcome::default()).0, "~");
        assert_eq!(info.render(16, Outcome::default()).0, "[container] ~");
        info.identity = "deploy@host".into();
        let kube = |production| Outcome {
            kube: Some(crate::kube::Label {
                text: if production {
                    "PROD target"
                } else {
                    "k8s staging"
                }
                .into(),
                production,
            }),
            ..Outcome::default()
        };
        assert_eq!(info.render(13, kube(false)).0, "~");
        assert_eq!(info.render(13, kube(true)).0, "PROD target");
    }

    #[test]
    fn production_and_failure_take_priority() {
        let mut info = demo();
        let target = "PROD 東京 (payments)";
        let prod = || Outcome {
            kube: Some(crate::kube::Label {
                production: true,
                text: target.into(),
            }),
            signal: Some(Signal::SIGKILL),
            stopped: 1,
            ..outcome(2000, 2, 137)
        };
        for columns in 0..100 {
            let (header, _) = info.render(columns, prod());
            assert!(header.starts_with(target));
            assert!(header.width() <= target.width().max(columns.saturating_sub(1)));
        }
        let (header, input) = info.render(100, prod());
        assert!(header.starts_with("PROD 東京 (payments) ✘ 137 SIGKILL demo"));
        assert_eq!(input, "✦2 stopped:1 ! ❯ ");
        info.color = true;
        assert_eq!(
            info.render(5, prod()).0,
            format!("\x1b[1;31m{target}\x1b[0m")
        );
    }

    #[test]
    fn ascii_and_signal_provenance() {
        assert!(context(&[("LANG", "C")], false).ascii);
        assert!(!context(&[("LANG", "C"), ("LC_CTYPE", "UTF-8")], false).ascii);
        let mut info = context(&[("TERM", "dumb")], false);
        info.locked = true;
        info.cwd = "/app".into();
        for status in [1, 126, 127, 130, 137] {
            assert_eq!(
                info.render(80, outcome(0, 0, status)).0,
                format!("! {status} /app [locked]")
            );
        }
        let (header, input) = info.render(
            80,
            Outcome {
                signal: Some(Signal::SIGINT),
                stopped: 1,
                ..outcome(0, 1, 130)
            },
        );
        assert_eq!(header, "! 130 SIGINT /app [locked]");
        assert_eq!(input, "jobs:1 stopped:1 ! > ");
    }

    #[test]
    fn timing_jobs_and_exit_status() {
        let mut info = demo();
        let base = "demo on  main [!?] is 📦 v0.2.0 via 🦀 v1.101.0";
        for (ms, jobs, status, suffix, input) in [
            (1999, 0, 0, "", "❯ "),
            (2000, 1, 0, " took 2s", "✦ ❯ "),
            (3500, 2, 1, " took 3s", "✦2 ! ❯ "),
        ] {
            assert_eq!(
                info.render(80, outcome(ms, jobs, status)),
                (
                    format!("{}{base}{suffix}", if status == 0 { "" } else { "✘ 1 " }),
                    input.into()
                )
            );
        }
        info.color = true;
        let (header, input) = info.render(80, outcome(2000, 2, 1));
        assert_eq!(
            header,
            "\x1b[1;31m✘ 1\x1b[0m \x1b[1;36mdemo\x1b[0m on  \x1b[1;35mmain\x1b[0m\x1b[1;31m [!?]\x1b[0m is \x1b[1;38;5;208m📦 v0.2.0\x1b[0m via \x1b[1;31m🦀 v1.101.0\x1b[0m took \x1b[1;33m2s\x1b[0m"
        );
        assert_eq!(input, "\x1b[1;34m✦2\x1b[0m \x1b[1;31m❯\x1b[0m ");
        assert_eq!(info.render(80, Outcome::default()).1, "\x1b[1;32m❯\x1b[0m ");
    }

    #[test]
    fn location_width_and_untrusted_text() {
        let mut info = demo();
        info.git.as_mut().unwrap().branch = "🦀日本語".repeat(20);
        info.cwd.push("犬\n\x1b[2J");
        info.locked = true;
        assert_eq!(info.directory(), "demo/犬��[2J");
        for columns in 1..100 {
            let (header, input) = info.render(columns, outcome(2000, 1, 1));
            assert!(input.width() <= columns.saturating_sub(1).max(2));
            assert!(header.width() < columns, "{columns}: {header}");
            assert!(!header.chars().any(char::is_control));
            assert!(!header.ends_with(' '));
        }
        info.cwd.push("a/b/c");
        assert_eq!(info.directory(), "a/b/c");
        info = Snapshot {
            cwd: "/home/work/demo".into(),
            home: Some("/home".into()),
            ..Snapshot::default()
        };
        assert_eq!(info.render(80, Outcome::default()).0, "~/work/demo");
        info.cwd = "/home".into();
        assert_eq!(info.directory(), "~");
    }

    #[test]
    fn only_literal_package_version() {
        assert_eq!(
            package_version(
                "[package]\nrust-version='1.75'\nversion = '0.2.3-beta.1' # note\n[dependencies]\nversion='1.2.3'"
            ),
            Some("0.2.3-beta.1")
        );
        for bad in [
            "[dependencies]\nversion='1.2.3'",
            "[package]\nversion.workspace=true\n[workspace.package]\nversion='0.2.3'",
            "[package]\nversion='1.2.3\x1b[2J'",
            "description=\"\"\"\n[package]\nversion='1.2.3'\n\"\"\"",
        ] {
            assert_eq!(package_version(bad), None);
        }
    }

    #[test]
    fn busy_probe_does_not_lose_location() {
        static BUSY: AtomicBool = AtomicBool::new(true);
        let info = Snapshot::collect_with(&Settings::default(), &BUSY);
        assert_eq!(info.cwd, std::env::current_dir().unwrap());
        assert!(BUSY.load(Ordering::Relaxed));
    }

    fn executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn path_must_select_installed_rustc_or_proxy() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        let installed = cwd.join("installed/rustc");
        for dir in ["installed", "standalone", "proxy", "linked"] {
            fs::create_dir(cwd.join(dir)).unwrap();
        }
        executable(&installed);
        executable(&cwd.join("standalone/rustc"));
        let rustup = cwd.join("proxy/rustup");
        executable(&rustup);
        let hard_links = fs::hard_link(&rustup, cwd.join("proxy/rustc")).is_ok();
        std::os::unix::fs::symlink(&rustup, cwd.join("linked/rustc")).unwrap();
        for path in ["missing:installed", "proxy", "linked"] {
            let available =
                access(&installed, AccessFlags::X_OK).is_ok() && (path != "proxy" || hard_links);
            assert_eq!(
                selected_rustc(cwd, path, &installed).is_some(),
                available,
                "{path}"
            );
        }
        for path in ["missing", "standalone:proxy", "standalone:installed"] {
            assert!(selected_rustc(cwd, path, &installed).is_none(), "{path}");
        }
    }

    #[test]
    fn rust_manifest_is_data_only_and_respects_uncertainty() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("toolchains/fixture");
        let manifest = dir.join("lib/rustlib/multirust-channel-manifest.toml");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(
            root.join("settings.toml"),
            "default_toolchain = 'fixture'\n[overrides]\n",
        )
        .unwrap();
        fs::write(
            &manifest,
            "[pkg.cargo]\nversion='0.80.0'\n[pkg.rustc]\nversion='1.101.0 (fixture)'\n",
        )
        .unwrap();
        // Explicit selection avoids inheriting an enclosing project's override.
        assert!(rust_version(root, root, Some("fixture"), "toolchains/fixture/bin").is_none());
        executable(&dir.join("bin/rustc"));
        let usable = access(&dir.join("bin/rustc"), AccessFlags::X_OK).is_ok();
        fs::write(root.join("rust-toolchain.toml"), "").unwrap();
        assert!(rust_version(root, root, None, "toolchains/fixture/bin").is_none());
        assert_eq!(
            rust_version(root, root, Some("fixture"), "toolchains/fixture/bin").as_deref(),
            usable.then_some("1.101.0")
        );
        assert!(rust_version(root, root, Some("../fixture"), "toolchains/fixture/bin").is_none());
        assert!(read(&manifest, 8).is_none());
        let cargo = root.join("Cargo.toml");
        std::os::unix::fs::symlink(&manifest, &cargo).unwrap();
        assert!(read(&cargo, 65536).is_none());
        fs::remove_file(&cargo).unwrap();
        nix::unistd::mkfifo(&cargo, nix::sys::stat::Mode::S_IRUSR).unwrap();
        assert!(read(&cargo, 65536).is_none());
    }
}
