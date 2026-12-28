//! Prompt information is collected before readline, never in the editor.
use nix::{
    sys::signal::{killpg, Signal},
    unistd::Pid,
};
use std::{
    collections::VecDeque,
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Visits(VecDeque<PathBuf>);

impl Visits {
    pub fn change(&mut self, path: &Path) -> Result<(), String> {
        let old = std::env::current_dir().ok();
        std::env::set_current_dir(path).map_err(|e| format!("cd: {path:?}: {e}"))?;
        let current = std::env::current_dir().ok();
        self.0
            .retain(|p| Some(p) != current.as_ref() && Some(p) != old.as_ref());
        if let Some(previous) = old.filter(|p| Some(p) != current.as_ref()) {
            self.0.push_front(previous);
            self.0.truncate(64);
        }
        Ok(())
    }
    pub fn show(&self) {
        for (i, path) in self.0.iter().enumerate() {
            println!("{} {path:?}", i + 1);
        }
    }
    pub fn jump(&mut self, query: &str) -> Result<(), String> {
        let target = match query.parse::<usize>() {
            Ok(n) => self.0.get(n.wrapping_sub(1)),
            Err(_) if !query.is_empty() => {
                self.0.iter().find(|p| p.to_string_lossy().contains(query))
            }
            _ => None,
        }
        .cloned()
        .ok_or("jump: 履歴に該当するディレクトリがありません")?;
        self.change(&target)
    }
}

// Explicit opt-in only. Do not use the shell's configurable PATH, user Git
// configuration, prompts, network protocols, optional index writes or hooks.
fn git(args: &[&str]) -> Option<(i32, Vec<u8>)> {
    let mut child = Command::new("/usr/bin/git")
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
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code()?,
            Ok(None) if start.elapsed() < Duration::from_millis(400) => {
                std::thread::sleep(Duration::from_millis(2))
            }
            _ => {
                let _ = killpg(Pid::from_raw(child.id() as i32), Signal::SIGKILL);
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut buf = vec![];
    child.stdout.take()?.take(4096).read_to_end(&mut buf).ok()?;
    Some((status, buf))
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
    Some(format!("[{}{}] ", branch?, if dirty { "*" } else { "" }))
}
