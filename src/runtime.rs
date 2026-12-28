//! Unix プロセスとバイトストリーム。端末を操作するのは呼び出し側。
use crate::parser::{Command, Redirect};
use nix::{
    sys::{
        signal::{killpg, Signal},
        wait::{waitpid, WaitPidFlag, WaitStatus},
    },
    unistd::Pid,
};
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    io::{self, PipeReader, PipeWriter, Read},
    os::{
        fd::{AsFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::{Command as Process, Stdio},
    sync::{Arc, Condvar, Mutex},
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
    stopped: HashSet<Pid>,
    status: i32,
    finished: Option<Instant>,
}
impl Progress {
    fn state(&self) -> State {
        if self.active.is_empty() {
            State::Done(self.status)
        } else if self.stopped == self.active {
            State::Stopped
        } else {
            State::Running
        }
    }
}

type Monitor = Arc<(Mutex<Progress>, Condvar)>;

pub struct Job {
    pub pgid: Pid,
    pub label: String,
    progress: Monitor,
}

impl Job {
    pub fn state(&self) -> State {
        self.progress.0.lock().unwrap().state()
    }

    pub fn wait(&self) -> State {
        let (lock, ready) = &*self.progress;
        let state = lock.lock().unwrap();
        ready
            .wait_while(state, |s| s.state() == State::Running)
            .unwrap()
            .state()
    }

    pub fn signal(&self, sig: Signal) -> Result<(), String> {
        let mut state = self.progress.0.lock().unwrap();
        if state.active.is_empty() {
            return Ok(());
        }
        killpg(self.pgid, sig).map_err(|e| e.to_string())?;
        if matches!(sig, Signal::SIGCONT | Signal::SIGKILL) {
            state.stopped.clear();
        }
        Ok(())
    }
}

/// ジョブごとに回収する。プロンプトの入力待ち中も終了した子を残さない。
fn reap(pgid: Pid, last: Pid, progress: Monitor) {
    let flags = WaitPidFlag::WUNTRACED | WaitPidFlag::WCONTINUED;
    loop {
        let event = waitpid(Pid::from_raw(-pgid.as_raw()), Some(flags));
        let (lock, ready) = &*progress;
        let mut s = lock.lock().unwrap();
        let (pid, code) = match event {
            Ok(WaitStatus::Exited(pid, code)) => (pid, code),
            Ok(WaitStatus::Signaled(pid, sig, _)) => (pid, 128 + sig as i32),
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
                s.active.clear();
                ready.notify_all();
                return;
            }
            _ => continue,
        };
        if pid == last {
            s.status = code;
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

// 2>&1 はその時点の出力先を複製する。後からの > には追従しない。
fn redirect(cmd: &Command, process: &mut Process, mut output: Option<OwnedFd>) -> io::Result<()> {
    for r in &cmd.redirects {
        match r {
            Redirect::Input(path) => {
                process.stdin(File::open(path)?);
            }
            Redirect::Output {
                path,
                append,
                stderr,
            } => {
                let file = OpenOptions::new()
                    .write(true)
                    .create(true)
                    .append(*append)
                    .truncate(!append)
                    .open(path)?;
                if *stderr {
                    process.stderr(file);
                } else {
                    output = Some(file.into());
                }
            }
            Redirect::MergeError => {
                let fd = match &output {
                    Some(fd) => fd.try_clone()?,
                    None => io::stdout().as_fd().try_clone_to_owned()?,
                };
                process.stderr(fd);
            }
        }
    }
    if let Some(fd) = output {
        process.stdout(fd);
    }
    Ok(())
}

fn stage(
    cmd: &Command,
    group: Option<Pid>,
    input: Option<PipeReader>,
    last: bool,
    background: bool,
    capture: Option<&(PipeWriter, PipeWriter)>,
    prepare: &impl Fn(&mut Process) -> io::Result<()>,
) -> io::Result<(Pid, Option<PipeReader>)> {
    let mut p = Process::new(&cmd.program);
    p.args(&cmd.args)
        .process_group(group.map_or(0, Pid::as_raw));
    if let Some(reader) = input {
        p.stdin(reader);
    } else if background {
        p.stdin(Stdio::null());
    }
    if let Some((_, err)) = capture {
        p.stderr(err.try_clone()?);
    }
    let (next, output) = if last {
        (
            None,
            capture
                .map(|(out, _)| out.as_fd().try_clone_to_owned())
                .transpose()?,
        )
    } else {
        let (r, w) = io::pipe()?;
        (Some(r), Some(w.into()))
    };
    redirect(cmd, &mut p, output)?;
    if group.is_none() {
        prepare(&mut p)?;
    }
    // Child は下の waitpid で回収するため、ここでは待たない。
    let child = p.spawn()?;
    Ok((Pid::from_raw(child.id() as i32), next))
}

pub fn launch(
    commands: &[Command],
    label: &str,
    background: bool,
    capture: Option<&(PipeWriter, PipeWriter)>,
    prepare: impl Fn(&mut Process) -> io::Result<()>,
) -> io::Result<Job> {
    let mut children = Vec::new();
    let mut input = None;
    for (index, cmd) in commands.iter().enumerate() {
        let result = stage(
            cmd,
            children.first().copied(),
            input,
            index + 1 == commands.len(),
            background,
            capture,
            &prepare,
        );
        match result {
            Ok((pid, next)) => {
                children.push(pid);
                input = next;
            }
            Err(e) => {
                if let Some(first) = children.first() {
                    let _ = killpg(*first, Signal::SIGKILL);
                    for pid in children {
                        while waitpid(pid, None) == Err(nix::Error::EINTR) {}
                    }
                }
                return Err(io::Error::new(e.kind(), format!("{}: {e}", cmd.program)));
            }
        }
    }
    let pgid = children[0];
    let last = *children.last().unwrap();
    let progress = Arc::new((
        Mutex::new(Progress {
            active: children.into_iter().collect(),
            stopped: HashSet::new(),
            status: 0,
            finished: None,
        }),
        Condvar::new(),
    ));
    let monitor = progress.clone();
    thread::spawn(move || reap(pgid, last, monitor));
    Ok(Job {
        pgid,
        label: label.to_owned(),
        progress,
    })
}

// 結果を要求した式だけが、標準出力と標準エラーを並行して読み取る。
type Reader = thread::JoinHandle<io::Result<Vec<u8>>>;

fn collect(reader: PipeReader) -> Reader {
    thread::spawn(move || {
        const LIMIT: u64 = 8 * 1024 * 1024;
        let mut bytes = Vec::new();
        reader.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("捕捉する出力は各 8 MiB までです"));
        }
        Ok(bytes)
    })
}

pub struct Capture {
    pub job: Job,
    start: Instant,
    out: Reader,
    err: Reader,
}

pub struct Output {
    pub status: i32,
    pub duration: Duration,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Capture {
    pub fn spawn(commands: &[Command], label: &str) -> io::Result<Self> {
        let start = Instant::now();
        let (out, stdout) = io::pipe()?;
        let (err, stderr) = io::pipe()?;
        let out = collect(out);
        let err = collect(err);
        let job = launch(commands, label, true, Some(&(stdout, stderr)), |_| Ok(()))?;
        Ok(Self {
            job,
            start,
            out,
            err,
        })
    }

    pub fn finish(self, cancel: bool) -> Result<Output, String> {
        if cancel {
            self.job.signal(Signal::SIGKILL)?;
        }
        let State::Done(status) = self.job.wait() else {
            self.job.signal(Signal::SIGKILL)?;
            self.job.wait();
            return Err("捕捉中のジョブが停止したため中断しました".into());
        };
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
        Ok(Output {
            status,
            duration: end.duration_since(self.start),
            stdout: read(self.out)?,
            stderr: read(self.err)?,
        })
    }
}
