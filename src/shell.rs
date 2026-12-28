use crate::{
    helper::DynError,
    live::Live,
    parser::{self, Command, Gate, Pipeline},
    runtime::{self, Job, State},
};
use nix::{
    sys::signal::{signal, SigHandler, Signal},
    unistd::{tcgetpgrp, tcsetpgrp, Pid},
};
use rustyline::{error::ReadlineError, history::DefaultHistory, Editor};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal},
    path::PathBuf,
};

/// 実行エラー時にも端末をシェルへ戻す。
struct Terminal(Option<Pid>);
impl Terminal {
    fn give(&self, pgid: Pid) {
        if self.0.is_some() {
            if let Err(e) = tcsetpgrp(io::stdin(), pgid) {
                eprintln!("rush: tcsetpgrp: {e}");
            }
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

pub struct Shell {
    history: Option<PathBuf>,
    terminal: Option<Pid>,
    jobs: BTreeMap<usize, Job>,
    next_id: usize,
    status: i32,
    exit: Option<i32>,
}

impl Shell {
    pub fn new(history: Option<PathBuf>) -> Self {
        Self {
            history,
            terminal: tcgetpgrp(io::stdin()).ok(),
            jobs: BTreeMap::new(),
            next_id: 1,
            status: 0,
            exit: None,
        }
    }

    pub fn run(mut self) -> Result<(), DynError> {
        // 子から端末を取り戻す際にシェル自身が停止しないようにする。
        unsafe {
            signal(Signal::SIGTTOU, SigHandler::SigIgn)?;
        }
        let interactive = io::stdin().is_terminal();
        let history = self.history.take().filter(|_| interactive);
        let mut rl = Editor::<Live, DefaultHistory>::new()?;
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
        while self.exit.is_none() {
            let prompt = match (interactive, self.status) {
                (false, _) => "",
                (true, 0) => "rush 🙂 %> ",
                (true, _) => "rush 💀 %> ",
            };
            let line = match rl.readline(prompt) {
                Ok(line) if line.trim().is_empty() => continue,
                Ok(line) => line,
                Err(ReadlineError::Interrupted) => continue,
                Err(ReadlineError::Eof) => break,
                Err(e) => return Err(e.into()),
            };
            if interactive {
                rl.add_history_entry(line.as_str())?;
            }
            match parser::parse(&line, |word| Ok(word.to_owned())) {
                Ok(plans) => self.execute(&line, plans),
                Err(e) => {
                    eprintln!("rush: {e}");
                    self.status = 2;
                }
            }
        }
        if let Some(path) = history {
            if let Err(e) = rl.append_history(&path) {
                eprintln!("rush: 履歴の書き込みに失敗: {e}");
            }
        }
        for job in self.jobs.values() {
            if !matches!(job.state(), State::Done(_)) {
                let _ = job.signal(Signal::SIGHUP);
                if job.state() == State::Stopped {
                    let _ = job.signal(Signal::SIGCONT);
                }
            }
        }
        std::process::exit(self.exit.unwrap_or(self.status))
    }

    fn execute(&mut self, line: &str, plans: Vec<Pipeline>) {
        for plan in plans {
            if self.exit.is_some() {
                break;
            }
            if (plan.gate == Gate::Failure && self.status == 0)
                || (plan.gate == Gate::Success && self.status != 0)
            {
                continue;
            }
            self.status = match self.pipeline(line, &plan) {
                Ok(status) => status,
                Err(e) => {
                    eprintln!("rush: {e}");
                    1
                }
            };
        }
    }

    fn pipeline(&mut self, line: &str, plan: &Pipeline) -> Result<i32, String> {
        if plan.commands.iter().any(|c| {
            matches!(
                c.program.as_str(),
                "exit" | "cd" | "jobs" | "fg" | "bg" | "wait"
            )
        }) {
            if plan.commands.len() != 1 || plan.background || !plan.commands[0].redirects.is_empty()
            {
                return Err("組み込みコマンドは単独で使ってください".into());
            }
            return self.builtin(&plan.commands[0]);
        }
        let tty = Terminal(if plan.background { None } else { self.terminal });
        let job =
            match runtime::launch(&plan.commands, line, plan.background, |pgid| tty.give(pgid)) {
                Ok(job) => job,
                Err(e) => {
                    eprintln!("rush: {e}");
                    return Ok(if e.kind() == io::ErrorKind::NotFound {
                        127
                    } else {
                        1
                    });
                }
            };
        if !plan.background {
            if let State::Done(code) = job.wait() {
                return Ok(code);
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        eprintln!("[{id}] {} {}", job.pgid, job.label);
        self.jobs.insert(id, job);
        Ok(if plan.background {
            0
        } else {
            128 + Signal::SIGTSTP as i32
        })
    }

    fn builtin(&mut self, c: &Command) -> Result<i32, String> {
        let arg = c.args.first();
        match c.program.as_str() {
            "cd" => {
                let path = arg
                    .map(PathBuf::from)
                    .or_else(dirs::home_dir)
                    .ok_or("cd: HOME not set")?;
                std::env::set_current_dir(&path)
                    .map_err(|e| format!("cd: {}: {e}", path.display()))?;
            }
            "exit" => {
                let code = arg
                    .map(|v| v.parse())
                    .transpose()
                    .map_err(|_| "usage: exit [status]")?
                    .unwrap_or(self.status);
                self.exit = Some(code);
                return Ok(code);
            }
            "jobs" => {
                for (id, job) in &self.jobs {
                    println!("[{id}] {:?} {} {}", job.state(), job.pgid, job.label);
                }
            }
            action => {
                let id = arg
                    .and_then(|s| s.trim_start_matches('%').parse::<usize>().ok())
                    .ok_or_else(|| format!("usage: {action} ID"))?;
                let job = self
                    .jobs
                    .get(&id)
                    .ok_or_else(|| format!("{action}: unknown job {id}"))?;
                let tty = Terminal(if action == "fg" { self.terminal } else { None });
                if action != "wait" && !matches!(job.state(), State::Done(_)) {
                    tty.give(job.pgid);
                    job.signal(Signal::SIGCONT)?;
                }
                if action == "bg" {
                    return Ok(0);
                }
                if let State::Done(code) = job.wait() {
                    self.jobs.remove(&id);
                    return Ok(code);
                }
                return Err(format!("job {id} stopped"));
            }
        }
        Ok(0)
    }
}
