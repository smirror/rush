//! Unix プロセスとバイトストリーム。端末を操作するのは呼び出し側。
#[cfg(target_os = "macos")]
pub mod darwin;
use crate::parser::{Command, Redirect};
use nix::{
    sys::{
        signal::{SigHandler, Signal, kill, killpg, signal},
        wait::{WaitPidFlag, WaitStatus, waitpid},
    },
    unistd::{Pid, getpgrp},
};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{File, OpenOptions},
    io::{self, PipeReader, PipeWriter, Read, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Command as Process, Stdio},
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Stopped,
    Done(i32),
}

struct Progress {
    active: HashSet<Pid>,
    guard: Option<Pid>,
    feeding: bool,
    cancel_input: bool,
    stopped: HashSet<Pid>,
    capture: bool,
    guard_interrupted: bool,
    status: i32,
    final_signal: Option<Signal>,
    interrupted: bool,
    finished: Option<Instant>,
}
impl Progress {
    fn state(&self, mode: Mode) -> State {
        if self.active.is_empty() && !self.feeding {
            return State::Done(self.status);
        }
        if self.stopped.is_empty() || self.cancel_input {
            return State::Running;
        }
        // A stream producer or body cannot be resumed with fg, nor can a
        // capture. Even one stopped stage can block every other stage on a
        // pipe indefinitely.
        if matches!(mode, Mode::Stream | Mode::Inline)
            || (self.capture && self.stopped.iter().any(|p| Some(*p) != self.guard))
            || self
                .active
                .iter()
                .all(|p| Some(*p) == self.guard || self.stopped.contains(p))
        {
            State::Stopped
        } else {
            State::Running
        }
    }
}

type Monitor = Arc<(Mutex<Progress>, Condvar)>;

/// スクリプトの同期実行は呼び出し元のジョブの一部。独立して停止・
/// 再開・中断できるのは対話ジョブと明示的な非同期ジョブだけ。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Script,
    Foreground,
    Background,
    Stream,
    Inline,
}

impl Mode {
    fn shared(self) -> bool {
        self == Self::Script
    }
    pub fn null_input(self, captured: bool) -> bool {
        use std::io::IsTerminal;
        self == Self::Background || captured || (self == Self::Inline && io::stdin().is_terminal())
    }
}

pub struct Job {
    pub pgid: Pid,
    pub stages: Vec<StageResult>,
    mode: Mode,
    pub label: String,
    progress: Monitor,
    guard: Option<Arc<Lease>>,
    abort: Option<PipeReader>,
}

/// The last reader, feeder or stage sends a normal-release byte. If a
/// containing function stage is killed, the kernel closes all of these FDs
/// without a byte, so a nested private group can detect its lost owner.
struct Lease(std::process::ChildStdin);
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.0.write_all(b".");
    }
}

/// Each child publishes exactly one terminal event. Readers need not retain
/// a Job (or its arguments), nor compete with its sole waitpid thread.
pub type StageResult = Arc<std::sync::OnceLock<(i32, Option<i32>)>>;

impl Job {
    // Only called after the foreground worker has exited. The writer is
    // close-on-exec in the worker, so grandchildren cannot hold it open.
    pub fn function_aborted(&mut self) -> io::Result<bool> {
        let Some(mut reader) = self.abort.take() else {
            return Ok(false);
        };
        match reader.read_exact(&mut [0]) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
            Err(e) => Err(e),
        }
    }

    // Managed jobs cannot be returned to the interactive jobs table. Close
    // the caller's lease, never the ones still held by pipe readers/feeders.
    // A stopped or cancelled private group must be reaped before returning.
    pub fn finish_managed(
        &mut self,
        cancel: bool,
        interrupted: impl Fn() -> bool,
    ) -> Result<i32, String> {
        if !cancel {
            self.guard.take();
        }
        let state = if cancel {
            None
        } else if self.mode.shared() {
            // Never signal the shared group. On SIGINT abandon unread input,
            // even if a descendant still holds it, then keep reaping.
            if self.wait_interruptible(&interrupted).is_none() {
                self.progress.0.lock().unwrap().cancel_input = true;
            }
            Some(self.wait())
        } else {
            self.wait_interruptible(interrupted)
        };
        if let Some(State::Done(code)) = state {
            return Ok(code);
        }
        self.signal(Signal::SIGKILL)?;
        self.guard.take();
        let State::Done(code) = self.wait() else {
            return Err("ジョブの回収に失敗しました".into());
        };
        if state == Some(State::Stopped) {
            return Err("ジョブが停止したため中断しました".into());
        }
        Ok(code)
    }

    pub fn state(&self) -> State {
        self.progress.0.lock().unwrap().state(self.mode)
    }

    // Only the final stage supplies the pipeline status. Never infer a
    // signal from the exit code, or include the private group guard.
    pub fn final_signal(&self) -> Option<Signal> {
        self.progress.0.lock().unwrap().final_signal
    }

    // 最終段の終了コードとは独立に、いずれかの段が SIGINT で終了したかを残す。
    pub fn interrupted(&self) -> bool {
        self.progress.0.lock().unwrap().interrupted
    }

    // True once the guard reports SIGINT to the private group. A stage that
    // merely exits with 130 or dies of SIGINT does not set it.
    pub fn interrupt_probe(&self) -> impl Fn() -> bool + use<> {
        let progress = self.progress.clone();
        move || progress.0.lock().unwrap().guard_interrupted
    }

    pub fn wait(&self) -> State {
        let (lock, ready) = &*self.progress;
        let state = lock.lock().unwrap();
        ready
            .wait_while(state, |s| s.state(self.mode) == State::Running)
            .unwrap()
            .state(self.mode)
    }

    /// シグナルハンドラから Condvar は操作できないため、中断可能な場合だけ
    /// 待ち時間を区切る。子の状態変化は通常通り即座に通知される。
    pub fn wait_interruptible(&self, interrupted: impl Fn() -> bool) -> Option<State> {
        let (lock, ready) = &*self.progress;
        let mut progress = lock.lock().unwrap();
        while progress.state(self.mode) == State::Running {
            if interrupted() {
                return None;
            }
            (progress, _) = ready
                .wait_timeout(progress, Duration::from_millis(20))
                .unwrap();
        }
        Some(progress.state(self.mode))
    }

    pub fn signal(&self, sig: Signal) -> Result<(), String> {
        let mut state = self.progress.0.lock().unwrap();
        if sig == Signal::SIGKILL {
            state.cancel_input = true;
        }
        if state.active.is_empty() {
            return Ok(());
        }
        if self.mode.shared() {
            return Err("共有プロセスグループには送信できません".into());
        }
        killpg(self.pgid, sig).map_err(|e| e.to_string())?;
        if matches!(sig, Signal::SIGCONT | Signal::SIGKILL) {
            state.stopped.clear();
        }
        Ok(())
    }
}

/// ジョブごとに回収する。プロンプトの入力待ち中も終了した子を残さない。
fn reap(
    pgid: Pid,
    last: Pid,
    progress: Monitor,
    mode: Mode,
    mut stages: std::collections::HashMap<Pid, StageResult>,
    mut lease: Option<Arc<Lease>>,
) {
    // 共有グループの停止は外側のシェルが扱う。再開直後に古い停止通知で
    // 待機を抜けると、子の終了前に次の文を実行してしまう。
    let flags = if mode == Mode::Script {
        WaitPidFlag::empty()
    } else {
        WaitPidFlag::WUNTRACED | WaitPidFlag::WCONTINUED
    };
    loop {
        let event = waitpid(Pid::from_raw(-pgid.as_raw()), Some(flags));
        let (lock, ready) = &*progress;
        let mut s = lock.lock().unwrap();
        let (pid, code, signal) = match event {
            Ok(WaitStatus::Exited(pid, code)) => (pid, code, None),
            Ok(WaitStatus::Signaled(pid, sig, _)) => {
                s.interrupted |= sig == Signal::SIGINT;
                (pid, 128 + sig as i32, Some(sig))
            }
            Ok(WaitStatus::Stopped(pid, Signal::SIGSTOP)) if s.guard == Some(pid) => {
                // The guard translated terminal SIGINT to a self-stop. It is
                // still a live group leader: escalate before releasing the ID,
                // including when no stage is left but a pipe is still open.
                s.interrupted = true;
                s.guard_interrupted = true;
                s.cancel_input = true;
                s.stopped.clear();
                let _ = killpg(pgid, Signal::SIGKILL);
                continue;
            }
            Ok(WaitStatus::Stopped(pid, _)) => {
                s.stopped.insert(pid);
                ready.notify_all();
                continue;
            }
            Ok(WaitStatus::Continued(pid)) => {
                s.stopped.remove(&pid);
                continue;
            }
            Err(nix::Error::EINTR) => continue,
            Err(e) => {
                eprintln!("rush: waitpid: {e}");
                s.status = 1;
                s.final_signal = None;
                s.active.clear();
                ready.notify_all();
                return;
            }
            _ => continue,
        };
        if let Some(slot) = stages.remove(&pid) {
            let _ = slot.set((code, signal.map(|sig| sig as i32)));
            if stages.is_empty() {
                lease.take();
            }
        }
        if pid == last {
            s.status = code;
            s.final_signal = signal;
        }
        s.stopped.remove(&pid);
        s.active.remove(&pid);
        ready.notify_all();
        if s.active.is_empty() {
            s.finished = Some(Instant::now());
            return;
        }
    }
}

// FIFO の open は相手が来るまで待つ。親での open も、spawn が exec を
// 待つ pre_exec 内の open も避ける。転送のある段だけ同じ実行ファイルの
// 専用入口を経由し、子が転送を適用してから同じ PID で目的のコマンドに移る。
pub const STAGE: &str = "--rush-internal-stage";
pub const STREAM_GUARD: &str = "--rush-internal-stream-guard";

// Do not exit on SIGINT before the parent can kill any pipe holders that
// ignored the signal. Only the helper stops itself, never the caller's group.
extern "C" fn guard_interrupt(_: i32) {
    // SAFETY: getpid and kill are async-signal-safe.
    unsafe {
        nix::libc::kill(nix::libc::getpid(), nix::libc::SIGSTOP);
    }
}

pub fn guard_pipes() -> io::Result<()> {
    // SAFETY: a freshly exec'd single-threaded helper, with the handler above.
    unsafe {
        signal(Signal::SIGINT, SigHandler::Handler(guard_interrupt))?;
    }
    // Arm only over the private startup handshake. A user typing the
    // internal entry point with null stdin must not signal a process group.
    let mut handshake = [0; 8];
    io::stdin().read_exact(&mut handshake)?;
    if &handshake != b"rush-pg\0" || getpgrp() != nix::unistd::getpid() {
        return Err(io::Error::other("invalid guard handshake"));
    }
    io::stdout().write_all(b"\n")?;
    let mut release = [0];
    if io::stdin().read(&mut release)? == 0 && getpgrp() == nix::unistd::getpid() {
        // Never target the invoking shell or another job. Only this group's
        // leader may clean up a nested stream after its worker disappeared.
        let _ = killpg(getpgrp(), Signal::SIGKILL);
    }
    Ok(())
}

fn process(cmd: &Command, env: &Environment, abort: Option<PipeWriter>) -> io::Result<Process> {
    let mut p = if cmd.redirects.is_empty() && cmd.invocation.is_none() {
        Process::new(&cmd.program)
    } else {
        let mut helper = Process::new(std::env::current_exe()?);
        helper.arg(STAGE);
        for redirect in &cmd.redirects {
            match redirect {
                Redirect::Input(path) => helper.arg("<").arg(path),
                Redirect::Output {
                    path,
                    append,
                    stderr,
                } => {
                    let op = match (stderr, append) {
                        (false, false) => ">",
                        (false, true) => ">>",
                        (true, false) => "2>",
                        (true, true) => "2>>",
                    };
                    helper.arg(op).arg(path)
                }
                Redirect::MergeError => helper.arg("2>&1"),
            };
        }
        if let Some(payload) = &cmd.invocation {
            // The typed snapshot is private to this child. It is not placed in
            // argv, environment, stdin or a temporary file. Start the writer
            // independently: even a large snapshot cannot block pipeline setup.
            let (reader, mut writer) = io::pipe()?;
            let bytes = payload.clone();
            thread::Builder::new().spawn(move || {
                let _ = writer.write_all(&bytes);
            })?;
            helper.arg("--function").arg(reader.as_raw_fd().to_string());
            if let Some(writer) = &abort {
                helper.arg(writer.as_raw_fd().to_string());
            }
            // SAFETY: the closure owns both endpoints. Only async-signal-safe
            // fcntl runs after fork, leaving all other children CLOEXEC.
            unsafe {
                helper.pre_exec(move || {
                    if nix::libc::fcntl(reader.as_raw_fd(), nix::libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if let Some(writer) = &abort
                        && nix::libc::fcntl(writer.as_raw_fd(), nix::libc::F_SETFD, 0) < 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            return Ok(helper);
        }
        helper.arg("--").arg(&cmd.program);
        helper
    };
    p.args(&cmd.args);
    env.apply(&mut p);
    Ok(p)
}

pub fn launch_status(error: &io::Error) -> i32 {
    match error.kind() {
        io::ErrorKind::NotFound => 127,
        io::ErrorKind::PermissionDenied => 126,
        _ => 1,
    }
}
fn diagnostic(program: &str, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound if program == "la" => {
            "la: コマンドが見つかりません。ls -la または alias la='ls -la' を使えます".into()
        }
        io::ErrorKind::NotFound if program.contains('/') => {
            format!("{program:?}: 実行ファイルまたはインタープリターが見つかりません")
        }
        io::ErrorKind::NotFound => {
            format!("{program:?}: コマンドが見つかりません。名前と PATH を確認してください")
        }
        io::ErrorKind::PermissionDenied => {
            format!("{program:?}: 実行できません。権限とファイルの種類を確認してください")
        }
        _ => format!("{program:?}: {error}"),
    }
}

/// 展開済みの argv のみを扱い、入力行やパスをシェル構文として再解析しない。
pub fn exec_stage(
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> io::Result<std::process::ExitCode> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid stage arguments");
    loop {
        let op = args.next().ok_or_else(invalid)?;
        let op = op.to_str().ok_or_else(invalid)?;
        if op == "--function" {
            let fd = args
                .next()
                .and_then(|s| s.to_str()?.parse::<i32>().ok())
                .filter(|fd| *fd > 2)
                .ok_or_else(invalid)?;
            let mut payload = Vec::new();
            let mut buf = [0; 16384];
            loop {
                match nix::unistd::read(fd, &mut buf) {
                    Ok(0) => break,
                    Ok(n) => payload.extend_from_slice(&buf[..n]),
                    Err(nix::errno::Errno::EINTR) => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            nix::unistd::close(fd)?;
            let mut abort = if let Some(arg) = args.next() {
                use nix::fcntl::{FcntlArg::F_DUPFD_CLOEXEC, fcntl};
                use std::os::fd::FromRawFd;
                let raw = arg
                    .to_str()
                    .and_then(|s| s.parse::<i32>().ok())
                    .filter(|fd| *fd > 2)
                    .ok_or_else(invalid)?;
                // SAFETY: fcntl returns a fresh owned descriptor. Never assume
                // ownership of a descriptor number supplied on the command line.
                let writer = unsafe { File::from_raw_fd(fcntl(raw, F_DUPFD_CLOEXEC(3))?) };
                nix::unistd::close(raw)?;
                Some(writer)
            } else {
                None
            };
            let (code, failed) = crate::shell::function_stage(&payload)?;
            if failed && let Some(writer) = &mut abort {
                writer.write_all(b"!")?;
            }
            return Ok(code);
        }
        if op == "--" {
            break;
        }
        if op == "2>&1" {
            nix::unistd::dup2(1, 2)?;
            continue;
        }
        let path = args.next().ok_or_else(invalid)?;
        let (file, fd) = match op {
            "<" => (File::open(&path), 0),
            ">" | ">>" | "2>" | "2>>" => {
                let append = op.ends_with(">>");
                (
                    OpenOptions::new()
                        .write(true)
                        .create(true)
                        .append(append)
                        .truncate(!append)
                        .open(&path),
                    if op.starts_with('2') { 2 } else { 1 },
                )
            }
            _ => return Err(invalid()),
        };
        let file = file.map_err(|e| io::Error::new(e.kind(), format!("{path:?}: {e}")))?;
        nix::unistd::dup2(file.as_raw_fd(), fd)?;
    }
    let program = args.next().ok_or_else(invalid)?;
    let error = Process::new(&program).args(args).exec();
    eprintln!("rush: {}", diagnostic(&program.to_string_lossy(), &error));
    Ok(std::process::ExitCode::from(
        if error.kind() == io::ErrorKind::NotFound {
            127
        } else {
            126
        },
    ))
}

// 実行中の待機スレッドと競合しないよう、親の環境は書き換えない。
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Environment(BTreeMap<String, Option<String>>);
impl Environment {
    pub fn set(&mut self, name: &str, value: Option<String>) -> Result<(), String> {
        if value.as_ref().is_some_and(|v| v.contains('\0')) {
            return Err("環境変数に NUL は使えません".into());
        }
        self.0.insert(name.to_owned(), value);
        Ok(())
    }
    pub fn update_directories(&mut self, current: Option<&Path>, old: Option<&Path>) {
        // chdir already succeeded. OS paths cannot contain NUL; mask inherited
        // values if getcwd failed or the path cannot be represented in rush.
        for (name, path) in [("PWD", current), ("OLDPWD", old)] {
            self.0
                .insert(name.into(), path.and_then(Path::to_str).map(str::to_owned));
        }
    }
    pub fn get(&self, name: &str) -> Option<String> {
        self.0
            .get(name)
            .cloned()
            .unwrap_or_else(|| std::env::var(name).ok())
    }
    pub fn completion_path(&self) -> std::cell::OnceCell<String> {
        match self.0.get("PATH") {
            Some(value) => std::cell::OnceCell::from(value.clone().unwrap_or_default()),
            None => std::cell::OnceCell::new(),
        }
    }
    fn apply(&self, p: &mut Process) {
        for (name, value) in &self.0 {
            if let Some(value) = value {
                p.env(name, value);
            } else {
                p.env_remove(name);
            }
        }
    }
}

/// Set while the shell itself ignores SIGTTOU to reclaim its terminal.
static TTOU_IGNORED: AtomicBool = AtomicBool::new(false);

pub fn ignore_ttou() -> nix::Result<()> {
    // SAFETY: installing SIG_IGN runs no user code.
    unsafe { signal(Signal::SIGTTOU, SigHandler::SigIgn) }?;
    TTOU_IGNORED.store(true, Ordering::Relaxed);
    Ok(())
}

// Register after any terminal handoff: the child takes the terminal while
// SIGTTOU is still ignored, then execs with the default action.
fn restore_ttou(p: &mut Process) {
    if TTOU_IGNORED.load(Ordering::Relaxed) {
        // SAFETY: only async-signal-safe sigaction runs after fork.
        unsafe {
            p.pre_exec(|| {
                signal(Signal::SIGTTOU, SigHandler::SigDfl)?;
                Ok(())
            });
        }
    }
}

fn stage(
    process: io::Result<Process>,
    group: Option<Pid>,
    input: Option<PipeReader>,
    last: bool,
    mode: Mode,
    capture: Option<&(PipeWriter, Option<PipeWriter>)>,
    prepare: &impl Fn(&mut Process, bool) -> io::Result<Option<Pid>>,
) -> io::Result<(Pid, Option<PipeReader>)> {
    let mut p = process?;
    if !mode.shared() {
        p.process_group(group.map_or(0, Pid::as_raw));
    }
    let inherited = input.is_none();
    if let Some(reader) = input {
        p.stdin(reader);
    } else if mode.null_input(capture.is_some()) {
        p.stdin(Stdio::null());
    }
    if let Some((_, Some(err))) = capture {
        p.stderr(err.try_clone()?);
    }
    let next = if last {
        if let Some((out, _)) = capture {
            p.stdout(out.try_clone()?);
        }
        None
    } else {
        let (r, w) = io::pipe()?;
        p.stdout(w);
        Some(r)
    };
    if group.is_none()
        && mode == Mode::Foreground
        && let Some(pid) = prepare(&mut p, inherited && last && capture.is_none())?
    {
        return Ok((pid, next));
    }
    restore_ttou(&mut p);
    // Child は下の waitpid で回収するため、ここでは待たない。
    let child = p.spawn()?;
    Ok((Pid::from_raw(child.id() as i32), next))
}

pub fn launch(
    commands: &[Command],
    env: &Environment,
    label: &str,
    mode: Mode,
    capture: Option<&(PipeWriter, Option<PipeWriter>)>,
    prepare: impl Fn(&mut Process, bool) -> io::Result<Option<Pid>>,
    hand_over: impl Fn(Pid) -> io::Result<()>,
) -> io::Result<Job> {
    // A redirected function still runs in isolation, but an already-reported
    // failure must stop its caller. No exit code is available as a sentinel:
    // return accepts all 256 values. True pipelines and captures use status only.
    let (abort, mut report) = if commands.len() == 1
        && commands[0].invocation.is_some()
        && (!commands[0].redirects.is_empty() || commands[0].bytes.is_some())
        && capture.is_none()
        && mode != Mode::Background
    {
        let (reader, writer) = io::pipe()?;
        (Some(reader), Some(writer))
    } else {
        (None, None)
    };
    let mut children = Vec::new();
    let (mut input, feed) = match &commands[0].bytes {
        Some(crate::parser::ByteInput::Data(data)) => {
            let (reader, writer) = io::pipe()?;
            use nix::fcntl::{FcntlArg, OFlag, fcntl};
            fcntl(writer.as_raw_fd(), FcntlArg::F_SETFL(OFlag::O_NONBLOCK))?;
            (Some(reader), Some((writer, data.clone())))
        }
        Some(_) => return Err(io::Error::other("未解決の標準入力")),
        None => (None, None),
    };
    // Every shell-owned pipe endpoint holds a lease on the private group.
    // A grandchild can keep any subset of stdin/stdout/stderr after all
    // stages exit. Releasing one direction must not strand the others.
    // A function stage can exit on SIGINT before its own children. Keep a
    // signal target for the whole foreground pipeline even without capture.
    // Function stages, byte-input stages and synchronous captures join that
    // guard, so its group gets the terminal before any of them starts.
    let guard_tty = mode == Mode::Foreground
        && (capture.is_some()
            || feed.is_some()
            || commands.iter().any(|cmd| cmd.invocation.is_some()));
    let guarded = !mode.shared()
        && (guard_tty
            || capture.is_some()
            || feed.is_some()
            || matches!(mode, Mode::Inline | Mode::Background));
    let (guard_pid, guard) = if guarded {
        let mut helper = Process::new(std::env::current_exe()?);
        helper
            .arg(STREAM_GUARD)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = helper.spawn()?;
        let pid = Pid::from_raw(child.id() as i32);
        // Handshake while the helper is still in the background. As terminal
        // owner it could be stopped by Ctrl+Z, or stop itself on SIGINT, and
        // never answer. Hand over only once it is ready, before the first
        // stage; later stops are observed by the group reaper.
        let mut ready = child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"rush-pg\0")
            .and_then(|_| child.stdout.take().unwrap().read_exact(&mut [0u8]));
        if guard_tty {
            ready = ready.and_then(|_| hand_over(pid));
        }
        if let Err(e) = ready {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        (
            Some(pid),
            child.stdin.take().map(|stdin| Arc::new(Lease(stdin))),
        )
    } else {
        (None, None)
    };
    for (index, cmd) in commands.iter().enumerate() {
        let result = stage(
            process(cmd, env, report.take()),
            guard_pid.or_else(|| children.first().copied()),
            input,
            index + 1 == commands.len(),
            mode,
            capture,
            &prepare,
        );
        match result {
            Ok((pid, next)) => {
                children.push(pid);
                input = next;
            }
            Err(e) => {
                if let Some(pid) = guard_pid {
                    children.insert(0, pid);
                }
                if let Some(first) = children.first() {
                    if mode.shared() {
                        // 親や同じジョブの他のコマンドには送らない。
                        for &pid in &children {
                            let _ = kill(pid, Signal::SIGKILL);
                        }
                    } else {
                        let _ = killpg(*first, Signal::SIGKILL);
                    }
                    for pid in children {
                        while waitpid(pid, None) == Err(nix::Error::EINTR) {}
                    }
                }
                return Err(io::Error::new(e.kind(), diagnostic(&cmd.program, &e)));
            }
        }
    }
    let pgid = if mode.shared() {
        getpgrp()
    } else {
        guard_pid.unwrap_or(children[0])
    };
    let last = *children.last().unwrap();
    let stages: Vec<StageResult> = children.iter().map(|_| StageResult::default()).collect();
    let by_pid = children
        .iter()
        .copied()
        .zip(stages.iter().cloned())
        .collect();
    let progress = Arc::new((
        Mutex::new(Progress {
            active: children.into_iter().chain(guard_pid).collect(),
            guard: guard_pid,
            feeding: feed.is_some(),
            cancel_input: false,
            stopped: HashSet::new(),
            capture: capture.is_some(),
            guard_interrupted: false,
            status: 0,
            final_signal: None,
            interrupted: false,
            finished: None,
        }),
        Condvar::new(),
    ));
    if let Some((mut writer, data)) = feed {
        let done = progress.clone();
        let input_lease = guard.clone();
        // Never wait for a reader on the launching thread. A descendant may
        // inherit stdin even after all pipeline children have exited.
        thread::spawn(move || {
            use nix::poll::{PollFd, PollFlags, poll};
            use std::os::fd::AsFd;
            let mut rest = &data[..];
            // The reader, not its original parent, owns the pipe lifetime.
            while !rest.is_empty() && !done.0.lock().unwrap().cancel_input {
                match writer.write(rest) {
                    Ok(0) => break,
                    Ok(n) => rest = &rest[n..],
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        let _ = poll(
                            &mut [PollFd::new(writer.as_fd(), PollFlags::POLLOUT)],
                            25u16,
                        );
                    }
                    Err(_) => break, // EPIPE: downstream deliberately stopped reading.
                }
            }
            drop(writer);
            drop(input_lease);
            let mut progress = done.0.lock().unwrap();
            progress.feeding = false;
            if progress.active.is_empty() {
                progress.finished = Some(Instant::now());
            }
            done.1.notify_all();
        });
    }
    let monitor = progress.clone();
    let stage_lease = guard.clone();
    thread::spawn(move || reap(pgid, last, monitor, mode, by_pid, stage_lease));
    Ok(Job {
        pgid,
        stages,
        abort,
        mode,
        label: label.to_owned(),
        progress,
        // The caller must never wait on its own lease. Stream/collect own
        // the reading side; stages and feeders release theirs independently.
        guard: if capture.is_some() { guard } else { None },
    })
}

// 結果を要求した式だけが、標準出力と標準エラーを並行して読み取る。
type Reader = thread::JoinHandle<io::Result<Vec<u8>>>;

// EOF may never come: a descendant can outlive the job while holding the pipe.
// A byte on `cancel` stops the reader without timed wakeups.
fn collect(
    mut reader: PipeReader,
    guard: Option<Arc<Lease>>,
    cancel: PipeReader,
    alive: mpsc::Sender<()>,
    stop: Arc<PipeWriter>,
) -> Reader {
    thread::spawn(move || {
        use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
        use std::os::fd::AsFd;
        let _keep_group = guard;
        // Dropping both senders tells `finish` that both readers have ended.
        let _alive = alive;
        // Only readers own the cancellation writer: a finished capture keeps
        // no descriptors while it waits to be awaited.
        let _stop = stop;
        const LIMIT: usize = 8 * 1024 * 1024;
        let mut bytes = Vec::new();
        let mut buf = [0; 16384];
        let mut drain = 64;
        loop {
            let mut fds = [
                PollFd::new(reader.as_fd(), PollFlags::POLLIN),
                PollFd::new(cancel.as_fd(), PollFlags::POLLIN),
            ];
            if let Err(e) = poll(&mut fds, PollTimeout::NONE) {
                if e == nix::Error::EINTR {
                    continue;
                }
                return Err(e.into());
            }
            if fds[1].revents().is_some_and(|events| !events.is_empty()) {
                // Keep what is already buffered, but never wait for a holder.
                // The bound also stops one that keeps writing.
                if drain == 0 || fds[0].revents().is_none_or(|events| events.is_empty()) {
                    break;
                }
                drain -= 1;
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
            if bytes.len() > LIMIT {
                return Err(io::Error::other("捕捉する出力は各 8 MiB までです"));
            }
        }
        Ok(bytes)
    })
}

pub struct Capture {
    pub job: Job,
    start: Instant,
    out: Reader,
    err: Reader,
    // A byte on `stop` cancels the readers; `done` disconnects when they end.
    stop: Weak<PipeWriter>,
    done: mpsc::Receiver<()>,
}

pub struct Output {
    pub status: i32,
    pub signal: Option<Signal>,
    pub interrupted: bool,
    pub duration: Duration,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Capture {
    pub fn spawn(
        commands: &[Command],
        env: &Environment,
        label: &str,
        mode: Mode,
        prepare: impl Fn(&mut Process, bool) -> io::Result<Option<Pid>>,
        hand_over: impl Fn(Pid) -> io::Result<()>,
    ) -> io::Result<Self> {
        let start = Instant::now();
        let (out, stdout) = io::pipe()?;
        let (err, stderr) = io::pipe()?;
        let (cancel, stop) = io::pipe()?;
        let cancel_err = cancel.try_clone()?;
        let stop = Arc::new(stop);
        let (alive, done) = mpsc::channel();
        let mut job = launch(
            commands,
            env,
            label,
            mode,
            Some(&(stdout, Some(stderr))),
            prepare,
            hand_over,
        )?;
        let guard = job.guard.take();
        Ok(Self {
            job,
            start,
            stop: Arc::downgrade(&stop),
            out: collect(out, guard.clone(), cancel, alive.clone(), stop.clone()),
            err: collect(err, guard, cancel_err, alive, stop),
            done,
        })
    }

    pub fn finish(
        mut self,
        cancel: bool,
        interrupted: impl Fn() -> bool,
    ) -> Result<Output, String> {
        let status = self.job.finish_managed(cancel, &interrupted);
        // Wait for EOF, but let an interrupt abandon pipes held by descendants.
        // Never signal those processes: they may share the caller's group.
        // Cancelled and aborted jobs do not wait for such holders at all.
        let abandon = cancel || status.is_err();
        // After a terminal interrupt kills the private group, allow a moment
        // for EOF before abandoning a holder that left the group.
        let terminal_interrupt = self.job.interrupt_probe();
        let mut grace = 10u8;
        let tick = Duration::from_millis(20);
        let mut cut = false;
        while !abandon
            && !cut
            && self.done.recv_timeout(tick) == Err(mpsc::RecvTimeoutError::Timeout)
        {
            grace -= u8::from(terminal_interrupt());
            cut = grace == 0 || interrupted();
        }
        if (abandon || cut)
            && let Some(stop) = self.stop.upgrade()
        {
            // This can fail only if both readers have just ended.
            let _ = (&*stop).write_all(b".");
        }
        let end = self
            .job
            .progress
            .0
            .lock()
            .unwrap()
            .finished
            .unwrap_or_else(Instant::now);
        let read = |reader: Reader| {
            reader
                .join()
                .map_err(|_| "出力の回収に失敗")?
                .map_err(|e| e.to_string())
        };
        // Always join both readers, even when one exceeded the limit.
        let stdout = read(self.out);
        let stderr = read(self.err);
        if cut {
            // Incomplete output must not become a result.
            return Err("中断しました".into());
        }
        Ok(Output {
            status: status?,
            signal: self.job.final_signal(),
            interrupted: self.job.interrupted(),
            duration: end.duration_since(self.start),
            stdout: stdout?,
            stderr: stderr?,
        })
    }
}
