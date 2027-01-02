use crate::{
    helper::DynError,
    language::{Host, Language, Outcome, Output, Variables},
    live::Live,
    navigation::{Visits, git_label},
    parser::{self, Command, Gate, Pipeline},
    runtime::{self, Capture, Job, Mode, State},
    settings::{self, Prompt, Settings},
    timeline::Destination,
    workspace::Workspace,
};
use nix::{
    sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction, signal},
    unistd::{Pid, getpgrp, tcgetpgrp, tcsetpgrp},
};
use rustyline::{Editor, error::ReadlineError, history::DefaultHistory};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::process::CommandExt,
    },
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
};

// 前面ジョブの SIGINT と、wait 中などに直接受けた SIGINT を評価単位で保持する。
// 次のプロンプトまでは関数・ループ・条件実行のどこからでも中断を確認できる。
// An upstream SIGINT still aborts evaluation with 130, but it is not the
// final stage's signal. Keep it distinct from terminal and final SIGINT.
const UPSTREAM: u8 = 1;
const DIRECT_OR_FINAL: u8 = 2;
static INTERRUPTED: AtomicU8 = AtomicU8::new(0);
extern "C" fn interrupt(_: i32) {
    INTERRUPTED.store(DIRECT_OR_FINAL, Ordering::Relaxed);
}

fn job_interrupt(final_or_terminal: bool) {
    let source = if final_or_terminal {
        DIRECT_OR_FINAL
    } else {
        UPSTREAM
    };
    INTERRUPTED.fetch_or(source, Ordering::Relaxed);
}

// 対話中の Ctrl+\ は、wait に入ってから受けたものだけを wait が消費する。
static QUIT: AtomicBool = AtomicBool::new(false);
extern "C" fn quit(_: i32) {
    QUIT.store(true, Ordering::Relaxed);
}

fn catch_quit() -> nix::Result<SigAction> {
    let action = SigAction::new(
        SigHandler::Handler(quit),
        SaFlags::SA_RESTART,
        SigSet::empty(),
    );
    // SAFETY: the handler only performs an atomic store.
    unsafe { sigaction(Signal::SIGQUIT, &action) }
}

/// 実行エラー時にも端末をシェルへ戻す。
struct Terminal(Option<Pid>);
impl Terminal {
    fn owner() -> Option<Pid> {
        tcgetpgrp(io::stdin())
            .ok()
            .filter(|&pgid| pgid == getpgrp())
    }

    // グループ先頭の子が exec 前に端末を取得する。親側で spawn 後に
    // 切り替えると、先に read に入った子が SIGTTIN で停止し得る。
    fn prepare(&self, command: &mut std::process::Command) -> io::Result<()> {
        if self.0.is_none() {
            return Ok(());
        }
        let tty = io::stdin().as_fd().try_clone_to_owned()?;
        // SAFETY: process_group(0) 適用後、子では async-signal-safe な
        // getpid と tcsetpgrp のみを呼ぶ。tty は exec 時に自動で閉じる。
        unsafe {
            command.pre_exec(move || {
                if nix::libc::tcsetpgrp(tty.as_raw_fd(), nix::libc::getpid()) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(())
    }

    // Parent-side handoff to a ready pipe guard, only while rush still owns
    // the terminal. Dropping `self` reclaims it.
    fn hand_over(&self, pgid: Pid) -> io::Result<()> {
        if self.0.is_some() && Self::owner().is_some() {
            tcsetpgrp(io::stdin(), pgid)?;
        }
        Ok(())
    }

    fn give(&self, pgid: Pid) {
        if self.0.is_some()
            && let Err(e) = tcsetpgrp(io::stdin(), pgid)
        {
            eprintln!("rush: tcsetpgrp: {e}");
        }
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(shell) = self.0 {
            self.give(shell);
        }
    }
}

// @file: の一時ファイルは、停止・非同期実行中もジョブの回収まで保持する。
type Inputs = Vec<tempfile::TempPath>;

pub struct Shell {
    history_enabled: bool,
    controls_tty: bool,
    stream_depth: usize,
    interactive: bool,
    jobs: BTreeMap<usize, (Job, Inputs)>,
    next_id: usize,
    captures: BTreeMap<usize, (Capture, Inputs, Terminal)>,
    settings: Settings,
    visits: Visits,
    timeline: crate::timeline::Timeline,
    workspace: Workspace,
    status: i32,
    signal: Option<Signal>,
    launch_failed: bool,
    elapsed: std::time::Duration,
    exit: Option<i32>,
}

use crate::dispatch;

fn builtin(cmd: &Command) -> bool {
    cmd.invocation.is_none() && dispatch::builtin_name(&cmd.program)
}

/// Entry point after the stage helper has applied its ordered redirections.
pub fn function_stage(payload: &[u8]) -> io::Result<(std::process::ExitCode, bool)> {
    let (call, settings, workspace, status, next_id): (
        crate::language::Call,
        Settings,
        Workspace,
        i32,
        usize,
    ) = serde_json::from_slice(payload)?;
    let mut shell = Shell::new(false);
    shell.settings = settings;
    shell.workspace = workspace;
    shell.status = status;
    // Never allow a job handle from the calling process to name a local job.
    shell.next_id = next_id;
    let (code, failed) = call.invoke(&mut shell).unwrap_or_else(|e| {
        eprintln!("rush: {e}");
        (2, false)
    });
    Ok((
        std::process::ExitCode::from(shell.exit.unwrap_or(code) as u8),
        failed,
    ))
}

impl Shell {
    pub fn new(history_enabled: bool) -> Self {
        Self {
            history_enabled,
            controls_tty: Terminal::owner().is_some(),
            stream_depth: 0,
            interactive: false,
            jobs: BTreeMap::new(),
            next_id: 1,
            captures: BTreeMap::new(),
            settings: Settings::default(),
            visits: Visits::default(),
            timeline: Default::default(),
            workspace: Workspace::default(),
            status: 0,
            signal: None,
            launch_failed: false,
            elapsed: std::time::Duration::ZERO,
            exit: None,
        }
    }

    pub fn run(mut self, script: Option<&str>, argv: Vec<String>) -> Result<i32, DynError> {
        self.interactive = script.is_none() && io::stdin().is_terminal();
        if self.interactive && self.controls_tty {
            runtime::ignore_ttou()?;
        }
        // SAFETY: この時点では単一スレッド。ハンドラは atomic 操作のみ。
        // 捕捉したシグナルは exec で既定に戻り、前面のコマンドには通常通り届く。
        unsafe {
            // スクリプトも同じグループで SIGINT を受ける。子を回収してから終了する。
            signal(Signal::SIGINT, SigHandler::Handler(interrupt))?;
        }
        // 対話シェルは SIGQUIT で終了しない。継承した無視設定は wait の外では変えない。
        if self.interactive {
            let old = catch_quit()?;
            if matches!(old.handler(), SigHandler::SigIgn) {
                // SAFETY: 継承した無視設定へ戻すだけ。
                unsafe { sigaction(Signal::SIGQUIT, &old) }?;
            }
        }
        let mut language = Language::default();
        if let Some(source) = script {
            language.set_argv(argv);
            self.evaluate(&mut language, source);
        } else {
            self.repl(&mut language)?;
        }
        if self.script_interrupted() {
            return Ok(128 + Signal::SIGINT as i32);
        }
        Ok(self.exit.unwrap_or(self.status))
    }

    fn interrupted(&self) -> bool {
        INTERRUPTED.load(Ordering::Relaxed) != 0
    }

    fn script_interrupted(&self) -> bool {
        !self.interactive && self.interrupted()
    }

    // Every synchronous stream-body job is cancellable independently of the
    // producer. The interpreter keeps the terminal across record boundaries.
    fn mode(&self, background: bool) -> Mode {
        if background {
            Mode::Background
        } else if self.stream_depth != 0 {
            // Keep the interpreter in the foreground across record boundaries:
            // otherwise Ctrl+C can land on an already-exited body command.
            Mode::Inline
        } else if self.interactive {
            Mode::Foreground
        } else {
            Mode::Script
        }
    }

    // 起動時と引き渡し直前の両方で所有権を確認。親の PGID は保存も復元もしない。
    fn terminal(&self, foreground: bool) -> Terminal {
        Terminal(if foreground && self.interactive && self.controls_tty {
            Terminal::owner()
        } else {
            None
        })
    }

    // A synchronous capture takes the terminal before its first stage starts and
    // holds it until collected. Other captures start without it.
    fn start_capture(
        &self,
        commands: &[Command],
        label: &str,
        mode: Mode,
    ) -> io::Result<(Capture, Terminal)> {
        let tty = self.terminal(mode == Mode::Foreground);
        let capture = Capture::spawn(
            commands,
            &self.settings.env,
            label,
            mode,
            |cmd, _| tty.prepare(cmd).map(|()| None),
            |pgid| tty.hand_over(pgid),
        )?;
        Ok((capture, tty))
    }

    fn evaluate(&mut self, language: &mut Language, source: &str) {
        let started = self.interactive.then(std::time::Instant::now);
        let result = language.eval(source, self);
        if let Some(start) = started {
            self.elapsed = start.elapsed();
        }
        let interrupted = INTERRUPTED.load(Ordering::Relaxed);
        if interrupted != 0 {
            let signal = (interrupted & DIRECT_OR_FINAL != 0).then_some(Signal::SIGINT);
            self.set_status(&Outcome::completed(128 + Signal::SIGINT as i32, signal));
            return;
        }
        match result {
            // Empty blocks do not call set_status.
            Ok(0) => self.set_status(&Outcome::default()),
            Ok(code) => self.status = code,
            Err(e) => {
                eprintln!("rush: {e}");
                self.set_status(&Outcome::status(2));
            }
        }
    }

    fn repl(&mut self, language: &mut Language) -> Result<(), DynError> {
        let interactive = self.interactive;
        let home = interactive.then(dirs::home_dir).flatten();
        if let Some(home) = &home {
            self.settings.load(&home.join(".rushrc"));
        }
        // Search and suggestions only see the editor's history. In private mode
        // leave it empty: neither load a file nor add entries during the session.
        let record = interactive && self.history_enabled;
        let history = home
            .filter(|_| record)
            .map(|home| home.join(".rush_history"));
        let mut pending = Vec::new();
        let mut rl = Editor::<Live, DefaultHistory>::new()?;
        if interactive {
            // Ctrl+J inserts an editable line break. Enter submits the buffer.
            rl.bind_sequence(rustyline::KeyEvent::ctrl('J'), rustyline::Cmd::Newline);
        }
        if interactive && std::env::var_os("RUSH_NO_PREVIEW").is_none() {
            rl.set_helper(Some(Live::default()));
        }
        if let Some(path) = &history {
            match rl.load_history(path) {
                Ok(()) => (),
                Err(ReadlineError::Io(e)) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => eprintln!("rush: 履歴の読み込みに失敗: {e}"),
            }
        }
        let mut source = String::new();
        let mut depth: usize = 0;
        let mut git = None;
        let mut snapshot = None;
        while self.exit.is_none() && !self.script_interrupted() {
            if interactive {
                INTERRUPTED.store(0, Ordering::Relaxed);
            }
            if let Some(live) = rl.helper_mut() {
                live.configure(&self.settings);
                live.set_prefix(&source);
                live.refresh(language, &self.workspace, &self.timeline, |id| {
                    self.captures.contains_key(&id)
                });
                let handler = crate::live::ToggleCapture {
                    aliases: self.settings.aliases.clone(),
                    functions: language.function_names().cloned().collect(),
                };
                rl.bind_sequence(
                    rustyline::KeyEvent::alt('l'),
                    rustyline::EventHandler::Conditional(Box::new(handler)),
                );
            }
            let decorated;
            let prompt = if !interactive {
                ""
            } else if depth > 0 {
                "... "
            } else if matches!(self.settings.prompt, Prompt::Starship) {
                let info = snapshot
                    .get_or_insert_with(|| crate::prompt::Snapshot::collect(&self.settings));
                let (mut jobs, mut stopped) = (0, 0);
                let spawned = self.captures.values().map(|(capture, ..)| &capture.job);
                for job in self.jobs.values().map(|(job, _)| job).chain(spawned) {
                    match job.state() {
                        State::Done(_) => continue,
                        State::Stopped => stopped += 1,
                        State::Running => (),
                    }
                    jobs += 1;
                }
                let columns = rl.dimensions().map_or(80, |(cols, _)| cols);
                let (header, input) = info.render(
                    columns,
                    crate::prompt::Outcome {
                        elapsed: self.elapsed,
                        jobs,
                        stopped,
                        status: self.status,
                        signal: self.signal,
                        launch_failed: self.launch_failed,
                        kube: crate::kube::View::new(&self.settings).prompt(),
                    },
                );
                // Only the editable line belongs to rustyline. Redraws (including
                // after a resize) must not repeat the blank line or the header.
                writeln!(io::stdout(), "\n{header}")?;
                decorated = input;
                &decorated
            } else {
                let prompt = match (&self.settings.prompt, self.status) {
                    (Prompt::Fixed(ok, _), 0) => ok.as_str(),
                    (Prompt::Fixed(_, fail), _) => fail.as_str(),
                    (_, 0) => "rush 🙂 %> ",
                    _ => "rush 💀 %> ",
                };
                if self.settings.git_prompt {
                    let label = git.get_or_insert_with(|| git_label().unwrap_or_default());
                    decorated = format!("{label}{prompt}");
                    &decorated
                } else {
                    prompt
                }
            };
            let line = match rl.readline(prompt) {
                Ok(line) if line.trim().is_empty() => continue,
                Ok(line) => line,
                Err(ReadlineError::Interrupted) => {
                    source.clear();
                    pending.clear();
                    depth = 0;
                    continue;
                }
                Err(ReadlineError::Eof) => {
                    if depth > 0 {
                        eprintln!("rush: ブロックを閉じる }} が必要です");
                        self.set_status(&Outcome::status(2));
                    }
                    break;
                }
                Err(e) => return Err(e.into()),
            };
            depth = crate::live::block_depth(depth, &line);
            source.push_str(&line);
            source.push('\n');
            // Preserve each Enter submission (including embedded Ctrl+J breaks),
            // but commit them only when the whole block has been accepted.
            if record {
                pending.push(line);
            }
            if depth == 0 {
                for entry in pending.drain(..) {
                    rl.add_history_entry(entry)?;
                }
                self.evaluate(language, &source);
                snapshot = None;
                // Piped input is incremental, but a failed try: ends the script,
                // not just the line or block that happened to contain it.
                if !interactive && language.failed.is_some() {
                    break;
                }
                git = None;
                source.clear();
            }
        }
        if let Some(path) = history
            && let Err(e) = rl.append_history(&path)
        {
            eprintln!("rush: 履歴の書き込みに失敗: {e}");
        }
        Ok(())
    }

    fn last_outcome(&self) -> Outcome {
        let mut outcome = Outcome::completed(self.status, self.signal);
        outcome.launch_failed = self.launch_failed;
        outcome
    }

    fn execute(&mut self, line: &str, language: &mut Language) -> Result<Outcome, String> {
        let plans = parser::parse_with(line, &|name| language.vars.has_function(name))
            .map_err(|e| e.to_string())?;
        let mut result = self.last_outcome();
        for plan in plans {
            if self.exiting() || language.failed.is_some() {
                break;
            }
            if (plan.gate == Gate::Failure && self.status == 0)
                || (plan.gate == Gate::Success && self.status != 0)
            {
                continue;
            }
            // && and || select pipelines; they don't create a process boundary.
            if let [cmd] = plan.commands.as_slice()
                && !plan.background
                && cmd.redirects.is_empty()
                && cmd.bytes.is_none()
                && language.vars.has_function(&cmd.program.source)
            {
                result = language.invoke(
                    &cmd.program.source,
                    cmd.args.iter().map(|word| word.source.as_str()),
                    self,
                )?;
                self.set_status(&result);
                continue;
            }
            let vars = &language.vars;
            let (mut plan, inputs) = self.resolve(plan, vars)?;
            let first = &mut plan.commands[0];
            let record = !matches!(first.program.as_str(), "timeline" | "flow");
            // Resolve the inner command once, before both recording and launch.
            let pin = if first.program == "pin" && first.invocation.is_none() {
                // An alias can introduce pin or replace it with an external command.
                // Check list positions only after dispatch, even for a one-item list.
                if let Some(pos) = &mut first.first_list {
                    if *pos < 2 {
                        return Err("pin の固定名とコマンド名にリスト展開は使えません".into());
                    }
                    *pos -= 2;
                }
                if let Err(error) = dispatch::pin_usage(&first.args, plan.background) {
                    let _ = writeln!(io::stderr().lock(), "rush: {error}");
                    result = Outcome::status(1);
                    self.set_status(&result);
                    continue;
                }
                if first.values.contains(&1) {
                    return Err(crate::word::VALUE_AS_COMMAND.into());
                }
                let name = first.args.remove(0);
                first.program = first.args.remove(0);
                first.values.clear(); // positions no longer match
                dispatch::resolve(&first.program, &self.settings.aliases, |n| {
                    vars.has_function(n)
                })
                .apply(first)?;
                if plan
                    .commands
                    .iter()
                    .any(|cmd| builtin(cmd) || cmd.invocation.is_some())
                {
                    return Err("pin は全段が外部コマンドのパイプライン専用です".into());
                }
                Some(name)
            } else {
                None
            };
            let output = if pin.is_some() {
                Destination::Pin
            } else {
                Destination::Stdout
            };
            let mode = self.mode(plan.background);
            let entry = record.then(|| self.timeline.begin(&plan, mode, output));
            let job = self.next_id;
            result = match self.pipeline(line, plan, inputs, pin, language) {
                Ok(status) => status,
                Err(e) => {
                    // stderr may have been sent to the same closed pipe as stdout.
                    let _ = writeln!(io::stderr().lock(), "rush: {e}");
                    Outcome::status(1)
                }
            };
            self.set_status(&result);
            if let Some(id) = entry {
                self.timeline
                    .finish(id, self.status, self.jobs.contains_key(&job).then_some(job));
            }
        }
        Ok(result)
    }

    fn pipeline(
        &mut self,
        line: &str,
        plan: Pipeline,
        inputs: Inputs,
        pin: Option<String>,
        language: &mut Language,
    ) -> Result<Outcome, String> {
        if let Some(name) = pin {
            self.workspace.validate_name(&name)?;
            let (capture, _tty) = self
                .start_capture(&plan.commands, line, self.mode(false))
                .map_err(|e| e.to_string())?;
            self.timeline.track(&capture.job);
            let output = self.collect(capture, false)?;
            io::stderr()
                .write_all(&output.stderr)
                .map_err(|e| e.to_string())?;
            if !self.interrupted() && output.status == 0 {
                self.workspace.pin(&name, output.stdout)?;
            }
            return Ok(Outcome::completed(output.status, output.signal));
        }
        if plan.commands.iter().any(builtin) {
            if plan.commands.len() != 1
                || plan.background
                || plan.commands[0].bytes.is_some()
                || !plan.commands[0].redirects.is_empty()
            {
                return Err("組み込みコマンドは単独で使ってください".into());
            }
            return self.builtin(&plan.commands[0], language);
        }
        let mode = self.mode(plan.background);
        let tty = self.terminal(mode == Mode::Foreground);
        let mut job = match runtime::launch(
            &plan.commands,
            &self.settings.env,
            line,
            mode,
            None,
            |cmd, _inherit| {
                #[cfg(target_os = "macos")]
                if _inherit
                    && tty.0.is_some()
                    && cmd.get_envs().next().is_none()
                    && plan.commands[0].invocation.is_none()
                    && plan.commands[0].redirects.is_empty()
                {
                    return runtime::darwin::suspended(cmd, |pid| {
                        tcsetpgrp(io::stdin(), pid).map_err(io::Error::from)
                    })
                    .map(Some);
                }
                tty.prepare(cmd)?;
                Ok(None)
            },
            |pgid| tty.hand_over(pgid),
        ) {
            Ok(job) => job,
            Err(e) => {
                eprintln!("rush: {e}");
                let mut outcome = Outcome::status(runtime::launch_status(&e));
                outcome.launch_failed = true;
                return Ok(outcome);
            }
        };
        self.timeline.track(&job);
        if !plan.background {
            // Scripts and loop bodies must notice SIGINT while input is still
            // being fed. Loop bodies also kill stages that ignore terminal
            // signals; shared script stages are only reaped.
            let state = if matches!(mode, Mode::Script | Mode::Inline) {
                State::Done(job.finish_managed(false, || self.interrupted())?)
            } else {
                job.wait()
            };
            if let State::Done(code) = state {
                return Self::foreground_status(job, code, language);
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        let _ = writeln!(io::stderr().lock(), "[{id}] {} {}", job.pgid, job.label);
        self.jobs.insert(id, (job, inputs));
        Ok(Outcome::status(if plan.background {
            0
        } else {
            128 + Signal::SIGTSTP as i32
        }))
    }

    fn foreground_status(
        mut job: runtime::Job,
        code: i32,
        language: &mut Language,
    ) -> Result<Outcome, String> {
        let signal = job.final_signal();
        if job.interrupted() {
            job_interrupt(signal == Some(Signal::SIGINT) || job.interrupt_probe()());
        }
        if code != 0 && job.function_aborted().map_err(|e| e.to_string())? {
            language.failed = Some(code);
        }
        Ok(Outcome::completed(code, signal))
    }

    fn builtin(&mut self, c: &Command, language: &mut Language) -> Result<Outcome, String> {
        if settings::directive(&c.program) {
            return self.settings.apply(c).map(|_| Outcome::default());
        }
        use dispatch::Action;
        match dispatch::action(&c.program, &c.args, self.interactive)? {
            Action::Workspace => {
                return self
                    .workspace
                    .run(c)
                    .ok_or("未対応の固定結果操作")?
                    .map(|_| Outcome::default());
            }
            Action::Cd(arg) => {
                let path = arg
                    .map(PathBuf::from)
                    .or_else(dirs::home_dir)
                    .ok_or("cd: HOME not set")?;
                self.visits.change(&path, &mut self.settings.env)?;
            }
            Action::PinFrom(name, field) => {
                self.workspace.pin(name, language.vars.bytes(field)?)?;
            }
            Action::Timeline => {
                self.timeline.show(&c.program, &c.args)?;
                return Ok(self.last_outcome());
            }
            Action::Reload => {
                let path = dirs::home_dir()
                    .ok_or("reload: HOME not set")?
                    .join(".rushrc");
                self.settings.reload(&path)?;
            }
            Action::Dirs => self.visits.show()?,
            Action::Jump(query) => self.visits.jump(query, &mut self.settings.env)?,
            Action::Exit(code) => {
                let code = code.unwrap_or(self.status);
                self.exit = Some(code);
                return Ok(Outcome::status(code));
            }
            Action::Jobs => {
                for (id, (job, _)) in &self.jobs {
                    crate::helper::outln!("[{id}] {:?} {} {}", job.state(), job.pgid, job.label)?;
                }
            }
            Action::Job(action, id) => {
                let (job, _) = self
                    .jobs
                    .get(&id)
                    .ok_or_else(|| format!("{action}: unknown job {id}"))?;
                let tty = self.terminal(action == "fg");
                if action != "wait" && !matches!(job.state(), State::Done(_)) {
                    tty.give(job.pgid);
                    job.signal(Signal::SIGCONT)?;
                }
                if action == "bg" {
                    return Ok(Outcome::default());
                }
                let state = if action == "wait" || !self.interactive {
                    // An inherited ignore is overridden only during an interactive
                    // wait, so commands still inherit it.
                    let previous = self
                        .interactive
                        .then(catch_quit)
                        .transpose()
                        .map_err(|e| e.to_string())?;
                    QUIT.store(false, Ordering::Relaxed);
                    let stop = || self.interrupted() || QUIT.load(Ordering::Relaxed);
                    let state = job.wait_interruptible(stop);
                    if let Some(previous) = previous {
                        // SAFETY: restores the action returned by sigaction.
                        let restored = unsafe { sigaction(Signal::SIGQUIT, &previous) };
                        restored.map_err(|e| e.to_string())?;
                    }
                    let Some(state) = state else {
                        let quitting = QUIT.swap(false, Ordering::Relaxed) && !self.interrupted();
                        let sig = if quitting {
                            Signal::SIGQUIT
                        } else {
                            Signal::SIGINT
                        };
                        return Ok(Outcome::completed(128 + sig as i32, Some(sig)));
                    };
                    state
                } else {
                    job.wait()
                };
                if let State::Done(code) = state {
                    let (job, _) = self.jobs.remove(&id).unwrap();
                    self.timeline.reaped(id, code);
                    if action == "fg" {
                        return Self::foreground_status(job, code, language);
                    }
                    return Ok(Outcome::completed(code, job.final_signal()));
                }
                return Err(format!("job {id} stopped"));
            }
        }
        Ok(Outcome::default())
    }

    fn resolve(
        &self,
        mut plan: Pipeline<parser::Word>,
        vars: &Variables,
    ) -> Result<(Pipeline, Inputs), String> {
        // Bind typed atoms before ordinary argv expansion. Quoted or dynamic
        // program names cannot turn an external launch into a function call.
        for cmd in &mut plan.commands {
            let name = &cmd.program.source;
            if vars.has_function(name) {
                let call =
                    vars.bind_stage(name, cmd.args.iter().map(|arg| arg.source.as_str()), self)?;
                let payload = serde_json::to_vec(&(
                    call,
                    &self.settings,
                    &self.workspace,
                    self.status,
                    self.next_id,
                ))
                .map_err(|e| e.to_string())?;
                cmd.invocation = Some(payload.into());
                cmd.args.clear();
            }
        }
        let mut inputs = Vec::new();
        let mut resolved = plan.resolve_parts(
            Some(&|| self.settings.env.get("HOME")),
            true,
            |word| {
                if let Some(name) = word.strip_prefix("$env.") {
                    return self.env_value(name);
                }
                if let Some(name) = word.strip_prefix('$') {
                    return vars.expand(name);
                }
                let Some(key) = word.strip_prefix('@') else {
                    return Ok(word);
                };
                let name = key.strip_prefix("file:").unwrap_or(key);
                let data = self
                    .workspace
                    .get(name)
                    .ok_or_else(|| format!("unknown pin: {name}"))?;
                if name == key {
                    return String::from_utf8(data.to_vec())
                        .map_err(|_| "バイナリには @file:NAME を使ってください".to_owned());
                }
                let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
                file.write_all(data).map_err(|e| e.to_string())?;
                let path = file
                    .path()
                    .to_str()
                    .ok_or("一時ファイル名が UTF-8 ではありません")?
                    .to_owned();
                inputs.push(file.into_temp_path());
                Ok(path)
            },
            |name| vars.spread(name),
        )?;
        for cmd in &mut resolved.commands {
            use crate::parser::ByteInput;
            if let Some(ByteInput::Name(token)) = &cmd.bytes {
                let bytes = if let Some(name) = token.strip_prefix('$') {
                    vars.bytes(name)?
                } else {
                    self.workspace
                        .get(&token[1..])
                        .ok_or_else(|| format!("unknown pin: {token}"))?
                        .to_vec()
                };
                cmd.bytes = Some(ByteInput::Data(bytes.into()));
            }
            if cmd.invocation.is_some() {
                continue;
            }
            dispatch::resolve(&cmd.program, &self.settings.aliases, |n| {
                vars.has_function(n)
            })
            .apply(cmd)?;
            settings::validate_alias(cmd)?;
        }
        Ok((resolved, inputs))
    }

    fn collect(&self, capture: Capture, cancel: bool) -> Result<runtime::Output, String> {
        // While the interpreter retains foreground ownership, an interrupt
        // must also abort the private group before joining its pipe readers.
        let retain_tty = !self.interactive || self.stream_depth != 0;
        // A synchronous capture already has the terminal. This handoff is for an
        // awaited spawn, which is never implicitly resumed.
        let tty = self.terminal(!cancel && !retain_tty);
        if !cancel && !retain_tty && !matches!(capture.job.state(), State::Done(_)) {
            tty.give(capture.job.pgid);
        }
        let terminal_interrupt = capture.job.interrupt_probe();
        let output = capture.finish(cancel, || retain_tty && self.interrupted());
        // An abandoned capture has no output that could report the interrupt.
        if !cancel {
            if terminal_interrupt() {
                job_interrupt(true);
            } else if let Ok(out) = &output
                && out.interrupted
            {
                job_interrupt(out.signal == Some(Signal::SIGINT));
            }
        }
        output
    }
}

mod stream;

impl Host for Shell {
    fn env_value(&self, name: &str) -> Result<String, String> {
        self.settings
            .env
            .get(name)
            .ok_or_else(|| format!("未定義の環境変数: {name:?}"))
    }

    fn visit_programs(
        &self,
        line: &str,
        known: &dyn Fn(&str) -> bool,
        visit: &mut dyn FnMut(&str),
    ) {
        if let Ok(plans) = parser::parse_with(line, known) {
            for plan in plans {
                for cmd in plan.commands {
                    visit(&cmd.program.source);
                }
            }
        }
    }

    fn single_pipeline(&self, line: &str, vars: &Variables) -> bool {
        parser::capture(line, &|name| vars.has_function(name)).is_ok()
    }

    fn stream(
        &mut self,
        line: &str,
        vars: &Variables,
    ) -> Result<Box<dyn crate::language::Records>, String> {
        let producer = stream::open(self, line, vars)?;
        self.stream_depth += 1;
        Ok(producer)
    }
    fn finish_stream(&mut self, id: u64, code: i32) {
        self.stream_depth -= 1;
        self.timeline.finish(id, code, None);
    }
    fn run(&mut self, line: &str, language: &mut Language) -> Result<Outcome, String> {
        self.execute(line, language)
    }
    fn capture(&mut self, line: &str, vars: &Variables, background: bool) -> Result<usize, String> {
        let plan = parser::capture(line, &|name| vars.has_function(name))?;
        let (plan, inputs) = self.resolve(plan, vars)?;
        if plan.commands.iter().any(builtin) {
            return Err("組み込みの捕捉はできません。外部コマンドはパスを明示してください".into());
        }
        let mode = self.mode(background);
        let (capture, tty) = self
            .start_capture(&plan.commands, line, mode)
            .map_err(|e| e.to_string())?;
        let id = self.next_id;
        self.next_id += 1;
        let entry = self.timeline.begin(&plan, mode, Destination::Capture);
        self.timeline.track(&capture.job);
        self.timeline.finish(entry, 0, Some(id));
        self.captures.insert(id, (capture, inputs, tty));
        Ok(id)
    }
    fn wait(&mut self, id: usize, cancel: bool) -> Result<Output, String> {
        let (capture, _inputs, _tty) = self
            .captures
            .remove(&id)
            .ok_or("このジョブはすでに回収されています")?;
        let stages = capture.job.stages.clone();
        let collected = self.collect(capture, cancel);
        self.timeline
            .reaped(id, collected.as_ref().map_or(1, |out| out.status));
        let out = collected?;
        Ok(Output {
            stdout: out.stdout,
            stderr: out.stderr,
            status: out.status,
            stages: stages
                .iter()
                .map(|s| s.get().copied().ok_or("段の終了結果がありません"))
                .collect::<Result<_, _>>()?,
            duration: out.duration,
        })
    }
    fn exiting(&self) -> bool {
        self.exit.is_some() || self.interrupted()
    }
    fn set_status(&mut self, status: &Outcome) {
        self.status = status.code;
        self.signal = status.signal;
        self.launch_failed = status.launch_failed;
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        for (job, _) in self.jobs.values() {
            if !matches!(job.state(), State::Done(_)) {
                let _ = job.signal(Signal::SIGHUP);
                if job.state() == State::Stopped {
                    let _ = job.signal(Signal::SIGCONT);
                }
            }
        }
        // Signal all producers first, then drain/reap them while their input
        // files are still owned. Don't abandon blocked reader threads at exit.
        for (capture, ..) in self.captures.values() {
            let _ = capture.job.signal(Signal::SIGKILL);
        }
        for (_, (capture, _inputs, _tty)) in std::mem::take(&mut self.captures) {
            let _ = capture.finish(true, || false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_errors_are_distinct_from_identical_numeric_returns() {
        let mut shell = Shell::new(false);
        let mut language = Language::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not-executable");
        for code in [127, 126] {
            if code == 126 {
                std::fs::write(&path, b"").unwrap();
            }
            let name = format!("plain{code}");
            shell.evaluate(&mut language, &format!("fn {name} {{\nreturn {code}\n}}"));
            shell.evaluate(&mut language, &format!("'{}'", path.display()));
            assert_eq!((shell.status, shell.launch_failed), (code, true));
            shell.evaluate(&mut language, &name);
            assert_eq!((shell.status, shell.launch_failed), (code, false));
        }
    }

    #[test]
    fn numeric_return_replaces_even_an_identical_signaled_status() {
        let mut shell = Shell::new(false);
        let mut language = Language::default();
        for signal in [Signal::SIGINT, Signal::SIGKILL] {
            let code = 128 + signal as i32;
            let name = format!("plain{code}");
            shell.evaluate(&mut language, &format!("fn {name} {{\nreturn {code}\n}}"));
            shell.set_status(&Outcome::completed(code, Some(signal)));
            assert_eq!(shell.signal, Some(signal));
            shell.evaluate(&mut language, &name);
            assert_eq!((shell.status, shell.signal), (code, None));
        }
    }
}
