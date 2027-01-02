//! Prompt information is collected before readline, never in the editor.
use crate::runtime::Environment;
use nix::{
    errno::Errno,
    poll::{PollFd, PollFlags, poll},
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use std::{
    collections::VecDeque,
    io::{ErrorKind, Read},
    os::{fd::AsFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Visits(VecDeque<PathBuf>);

impl Visits {
    pub fn change(&mut self, path: &Path, env: &mut Environment) -> Result<(), String> {
        let old = std::env::current_dir().ok();
        std::env::set_current_dir(path).map_err(|e| format!("cd: {path:?}: {e}"))?;
        let current = std::env::current_dir().ok();
        env.update_directories(current.as_deref(), old.as_deref());
        self.0
            .retain(|p| Some(p) != current.as_ref() && Some(p) != old.as_ref());
        if let Some(previous) = old.filter(|p| Some(p) != current.as_ref()) {
            self.0.push_front(previous);
            self.0.truncate(64);
        }
        Ok(())
    }
    pub fn show(&self) -> Result<(), String> {
        for (i, path) in self.0.iter().enumerate() {
            crate::helper::outln!("{} {path:?}", i + 1)?;
        }
        Ok(())
    }
    pub fn jump(&mut self, query: &str, env: &mut Environment) -> Result<(), String> {
        let target = match query.parse::<usize>() {
            Ok(n) => self.0.get(n.wrapping_sub(1)),
            Err(_) if !query.is_empty() => {
                self.0.iter().find(|p| p.to_string_lossy().contains(query))
            }
            _ => None,
        }
        .cloned()
        .ok_or("jump: 履歴に該当するディレクトリがありません")?;
        self.change(&target, env)
    }
}

// Explicit opt-in only. Do not use the shell's configurable PATH, user Git
// configuration, prompts, network protocols, optional index writes or hooks.
fn git(cwd: &Path, args: &[&str]) -> Option<(i32, Vec<u8>)> {
    git_in(cwd, None, args)
}

fn git_in(cwd: &Path, metadata: Option<&Path>, args: &[&str]) -> Option<(i32, Vec<u8>)> {
    let mut command = Command::new("/usr/bin/git");
    command
        .current_dir(cwd)
        .env_clear()
        .envs([
            ("PATH", "/usr/bin:/bin"),
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_ALLOW_PROTOCOL", ""),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ])
        .args([
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args);
    if let Some(dir) = metadata {
        command.env("GIT_DIR", dir).env("GIT_WORK_TREE", cwd);
    }
    let child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    collect(child, Duration::from_millis(400))
}

const PREFIX_LIMIT: usize = 4096;

// Drain even after the prefix is full: waiting for exit first can block Git
// on a full pipe. One deadline covers output, EOF and process termination.
fn collect(mut child: Child, budget: Duration) -> Option<(i32, Vec<u8>)> {
    let deadline = Instant::now() + budget;
    let result = drain(&mut child, deadline);
    if result.is_none() {
        let _ = killpg(Pid::from_raw(child.id() as i32), Signal::SIGKILL);
        let _ = child.wait();
    }
    result
}

fn drain(child: &mut Child, deadline: Instant) -> Option<(i32, Vec<u8>)> {
    let mut stdout = child.stdout.take()?;
    let mut prefix = Vec::with_capacity(PREFIX_LIMIT);
    let mut chunk = [0; 16384];
    let mut remaining_bytes = 8usize * 1024 * 1024;
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let mut fds = [PollFd::new(stdout.as_fd(), PollFlags::POLLIN)];
        match poll(&mut fds, u16::try_from(remaining.as_millis()).ok()?) {
            Err(Errno::EINTR) => continue,
            Err(_) | Ok(0) => return None,
            Ok(_) => (),
        }
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                remaining_bytes = remaining_bytes.checked_sub(n)?;
                prefix.extend_from_slice(&chunk[..n.min(PREFIX_LIMIT - prefix.len())]);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if let Some(status) = child.try_wait().ok()? {
            // A signal is neither config's exit 1 nor status's exit 0.
            return Some((status.code().unwrap_or(-1), prefix));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(2)));
    }
}

fn status(cwd: &Path, metadata: Option<&Path>) -> Option<Vec<u8>> {
    // Avoid invoking external clean/process filters during the worktree scan.
    if git(
        cwd,
        &[
            "config",
            "--includes",
            "--get-regexp",
            r"^filter\..*\.(clean|process)$",
        ],
    )?
    .0 != 1
    {
        return None;
    }
    let mut args = vec![
        "status",
        "--porcelain=v2",
        "--branch",
        "--untracked-files=normal",
        "--ignore-submodules=all",
    ];
    if let Some(dir) = metadata {
        // Transfer only a normalized boolean. Never copy project config,
        // includes, filters, commands, or text supplied by the repository.
        match git(cwd, &["config", "--type=bool", "--get", "core.fileMode"])? {
            (0, value) if value == b"false\n" => {
                std::fs::write(dir.join("config"), b"[core]\nfileMode = false\n").ok()?;
            }
            (0, value) if value == b"true\n" => (),
            (1, _) => (),
            _ => return None,
        }
        args.extend(["--show-stash", "--find-renames"]);
    } else {
        args.push("--no-renames");
    }
    let (status, output) = git_in(cwd, metadata, &args)?;
    (status == 0).then_some(output)
}

pub fn git_label() -> Option<String> {
    let output = status(Path::new("."), None)?;
    let mut branch = None;
    let mut dirty = false;
    for line in output.split(|b| *b == b'\n') {
        if let Some(name) = line.strip_prefix(b"# branch.head ") {
            let name = std::str::from_utf8(name).ok()?;
            if !name.chars().any(unsafe_char) {
                branch = Some(name.chars().take(48).collect::<String>());
            }
        } else if !line.is_empty() && !line.starts_with(b"# ") {
            dirty = true;
        }
    }
    // A truncated header alone is not evidence of a clean worktree.
    if !dirty && output.len() == PREFIX_LIMIT {
        return None;
    }
    Some(format!("[{}{}] ", branch?, if dirty { "*" } else { "" }))
}

pub(crate) fn unsafe_char(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub struct GitInfo {
    pub root: Option<PathBuf>,
    pub branch: String,
    pub marks: String,
}

pub fn git_info(cwd: &Path) -> Option<GitInfo> {
    use std::os::unix::fs::symlink;

    // Never scan the worktree under a configuration that could have changed
    // since the filter check. Only expose Git data, not config, commondir or
    // hooks, to status. Use absolute paths even in linked worktrees.
    let (0, paths) = git(
        cwd,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
        ],
    )?
    else {
        return None;
    };
    if paths.len() >= PREFIX_LIMIT {
        return None;
    }
    let mut paths = std::str::from_utf8(&paths).ok()?.lines().map(Path::new);
    let (root, local, common) = (paths.next()?, paths.next()?, paths.next()?);
    if paths.next().is_some()
        || !root.is_absolute()
        || !cwd.starts_with(root)
        || !local.is_absolute()
        || !common.is_absolute()
    {
        return None;
    }
    let temp = std::env::temp_dir().canonicalize().ok()?;
    if temp.starts_with(root) {
        return None;
    }
    let metadata = tempfile::Builder::new()
        .prefix("rush-git-")
        .tempdir_in(temp)
        .ok()?;
    // Git interprets a HEAD symlink as a symbolic ref, not a file alias.
    let head = crate::prompt::read(&local.join("HEAD"), 4096)?;
    std::fs::write(metadata.path().join("HEAD"), head).ok()?;
    for name in ["index", "objects", "refs", "packed-refs", "logs", "info"] {
        let source = if name == "index" { local } else { common };
        symlink(source.join(name), metadata.path().join(name)).ok()?;
    }
    let output = status(root, Some(metadata.path()))?;
    let (branch, mut marks) = parse_status(&output)?;
    // Upstream configuration stays in the real repo. This query reads the
    // commit graph only; it does not inspect or convert worktree contents.
    if let Some((0, bytes)) = git(
        cwd,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
    ) && let Ok(line) = std::str::from_utf8(&bytes)
        && let Some((ahead, behind)) = line.trim().split_once('\t')
    {
        marks.push_str(divergence(ahead, behind));
    }
    Some(GitInfo {
        root: Some(root.to_owned()),
        branch,
        marks,
    })
}

fn divergence(ahead: &str, behind: &str) -> &'static str {
    match (ahead.parse::<u64>(), behind.parse::<u64>()) {
        (Ok(0), Ok(0)) => "",
        (Ok(0), Ok(_)) => "⇣",
        (Ok(_), Ok(0)) => "⇡",
        (Ok(_), Ok(_)) => "⇕",
        _ => "",
    }
}

// A full prefix may end just before the first modified file, even if the
// last retained line is complete. Never present partial state as clean.
fn parse_status(output: &[u8]) -> Option<(String, String)> {
    if output.len() >= PREFIX_LIMIT || !output.ends_with(b"\n") {
        return None;
    }
    let mut branch = None;
    let mut flags = [false; 7];
    let mut upstream = "";
    for line in output.split(|b| *b == b'\n') {
        if let Some(name) = line.strip_prefix(b"# branch.head ") {
            let name = std::str::from_utf8(name).ok()?;
            if name.is_empty() || name.chars().any(unsafe_char) {
                return None;
            }
            branch = Some(name.to_owned());
        } else if let Some(counts) = line.strip_prefix(b"# branch.ab +") {
            let (ahead, behind) = std::str::from_utf8(counts).ok()?.split_once(" -")?;
            upstream = divergence(ahead, behind);
        } else if line.starts_with(b"# stash ") {
            flags[6] = true;
        } else {
            match line {
                [b'1' | b'2', b' ', x, y, b' ', ..] => {
                    flags[0] |= matches!(y, b'M' | b'T');
                    flags[2] |= *x != b'.';
                    flags[3] |= *x == b'D' || *y == b'D';
                    flags[4] |= *x == b'R' || *y == b'R';
                }
                [b'?', b' ', ..] => flags[1] = true,
                [b'u', b' ', ..] => flags[5] = true,
                _ => (),
            }
        }
    }
    let mut marks: String = "!?+✘»=$"
        .chars()
        .zip(flags)
        .filter_map(|(mark, set)| set.then_some(mark))
        .collect();
    marks.push_str(upstream);
    Some((branch?, marks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_git_porcelain_only_uses_complete_records() {
        let data = b"# branch.head feature/one\n# branch.ab +3 -1\n# stash 2\n1 .M rest\n? file\n2 R. rest\n1 .D rest\nu UU rest\n? another\n";
        assert_eq!(
            parse_status(data),
            Some(("feature/one".into(), "!?+✘»=$⇕".into()))
        );
        assert!(parse_status(b"# branch.head main\n# branch.ab +1 -0\n1 .M").is_none());
        let mut full = b"# branch.head main\n# branch.upstream ".to_vec();
        full.resize(PREFIX_LIMIT - 1, b'x');
        full.push(b'\n');
        assert!(parse_status(&full).is_none());
        assert_eq!(
            parse_status(b"# branch.head main\n# branch.ab +1 -0\n"),
            Some(("main".into(), "⇡".into()))
        );
        assert_eq!(
            parse_status(b"# branch.head main\n# branch.ab +0 -2\n"),
            Some(("main".into(), "⇣".into()))
        );
        assert!(parse_status(b"# branch.head topic").is_none());
        assert!(parse_status(b"# branch.head bad\x1b[2J\n").is_none());
    }

    #[test]
    fn git_output_is_bounded_and_timeout_discards_partial_results() {
        for (script, expected) in [
            ("printf topic; exit 1", Some((1, b"topic".to_vec()))),
            // Keep the pipe-pressure case independent of printf's maximum
            // field width (uutils rejects a 100,000-column number).
            (
                "exec /bin/dd if=/dev/zero bs=100000 count=1 2>/dev/null",
                Some((0, vec![0; PREFIX_LIMIT])),
            ),
            ("printf partial; exec /bin/sleep 5", None),
            ("exec 1>&-; exec /bin/sleep 5", None),
        ] {
            let child = Command::new("/bin/sh")
                .args(["-c", script])
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let start = Instant::now();
            assert_eq!(
                collect(child, Duration::from_millis(400)),
                expected,
                "{script}"
            );
            assert!(start.elapsed() < Duration::from_secs(2));
        }
    }
}
