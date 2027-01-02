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
fn git(args: &[&str]) -> Option<(i32, Vec<u8>)> {
    let child = Command::new("/usr/bin/git")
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
        .args(args)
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
            Ok(n) => prefix.extend_from_slice(&chunk[..n.min(PREFIX_LIMIT - prefix.len())]),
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

pub fn git_label() -> Option<String> {
    // Avoid invoking external clean/process filters during the worktree scan.
    if git(&[
        "config",
        "--includes",
        "--get-regexp",
        r"^filter\..*\.(clean|process)$",
    ])?
    .0 != 1
    {
        return None;
    }
    let (status, output) = git(&[
        "status",
        "--porcelain=v2",
        "--branch",
        "--untracked-files=normal",
        "--ignore-submodules=all",
        "--no-renames",
    ])?;
    if status != 0 {
        return None;
    }
    let mut branch = None;
    let mut dirty = false;
    for line in output.split(|b| *b == b'\n') {
        if let Some(name) = line.strip_prefix(b"# branch.head ") {
            let name = std::str::from_utf8(name).ok()?;
            if !name.chars().any(char::is_control) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
