//! Bounded session metadata. Do not tee streams or retain arguments/output.
use crate::{
    live,
    parser::{Pipeline, Redirect},
};
use std::{collections::VecDeque, fmt::Write, time::Instant};

#[derive(Default)]
pub struct Timeline {
    next: u64,
    entries: VecDeque<Entry>,
}
struct Entry {
    id: u64,
    start: Instant,
    status: Option<i32>,
    job: Option<usize>,
    elapsed: u128,
    label: String,
    flow: String,
    stages: Vec<crate::runtime::StageResult>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Destination {
    Stdout,
    Pin,
    Capture,
    Stream,
}

impl Timeline {
    pub fn numbers(&self) -> impl Iterator<Item = String> + '_ {
        self.entries.iter().rev().map(|e| e.id.to_string())
    }

    pub fn begin(
        &mut self,
        plan: &Pipeline,
        mode: crate::runtime::Mode,
        output: Destination,
    ) -> u64 {
        self.next += 1;
        if self.entries.len() == 64 {
            self.entries.pop_front();
        }
        let mut label = String::new();
        let mut flow = String::new();
        let captured = output != Destination::Stdout;
        let mut source = if mode.null_input(captured) {
            "null"
        } else {
            "stdin"
        };
        for (i, c) in plan.commands.iter().take(32).enumerate() {
            let name = c.program.chars().take(48).collect::<String>();
            if i != 0 {
                label.push_str(" | ");
            }
            let _ = write!(label, "{name:?}");
            let last = i + 1 == plan.commands.len();
            if c.bytes.is_some() {
                source = "bytes";
            }
            let mut dest = if !last {
                "pipe"
            } else {
                match output {
                    Destination::Pin => "pin",
                    Destination::Capture => "capture",
                    Destination::Stream => "stream",
                    Destination::Stdout => "stdout",
                }
            };
            let mut err = if captured && output != Destination::Stream {
                "captured stderr"
            } else {
                "stderr"
            };
            for redirect in &c.redirects {
                match redirect {
                    Redirect::Input(_) => source = "<file",
                    Redirect::MergeError => err = dest,
                    Redirect::Output { append, stderr, .. } => {
                        let target = if *append { ">>file" } else { ">file" };
                        if *stderr {
                            err = target;
                        } else {
                            dest = target;
                        }
                    }
                }
            }
            let kind = live::stream_kind(&c.program, &c.args);
            let _ = writeln!(
                flow,
                "  {}: {source} → {name:?} → {dest} [{kind}] 2→{err}",
                i + 1
            );
            source = if dest == "pipe" || err == "pipe" {
                "pipe"
            } else {
                "pipe(EOF)"
            };
        }
        if plan.commands.len() > 32 {
            label.push_str(" …");
            flow.push_str("  …\n");
        }
        self.entries.push_back(Entry {
            id: self.next,
            start: Instant::now(),
            status: None,
            job: None,
            elapsed: 0,
            label,
            flow,
            stages: Vec::new(),
        });
        self.next
    }
    // Called synchronously between begin and finish for external pipelines.
    pub fn track(&mut self, job: &crate::runtime::Job) {
        if let Some(e) = self.entries.back_mut() {
            e.stages = job.stages.iter().take(32).cloned().collect();
        }
    }
    pub fn finish(&mut self, id: u64, status: i32, job: Option<usize>) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.elapsed = entry.start.elapsed().as_millis();
            entry.job = job;
            entry.status = job.is_none().then_some(status);
        }
    }
    pub fn reaped(&mut self, job: usize, status: i32) {
        if let Some(id) = self
            .entries
            .iter()
            .find(|e| e.job == Some(job))
            .map(|e| e.id)
        {
            self.finish(id, status, None);
        }
    }
    pub fn show(&self, cmd: &str, args: &[String]) -> Result<(), String> {
        use crate::helper::outln;
        match (cmd, args) {
            ("timeline", []) => {
                for e in &self.entries {
                    let result = match e.status {
                        Some(0) => "ok 0".to_string(),
                        Some(n) => format!("error {n}"),
                        None => format!("job {} 未回収", e.job.unwrap_or_default()),
                    };
                    outln!("#{} {result} {}ms {}", e.id, e.elapsed, e.label)?;
                }
            }
            ("flow", [] | [_]) => {
                let entry = if let Some(n) = args.first() {
                    let id = n.parse::<u64>().map_err(|_| "usage: flow [NUMBER]")?;
                    self.entries.iter().find(|e| e.id == id)
                } else {
                    self.entries.back()
                }
                .ok_or("flow: 記録なし")?;
                for (i, line) in entry.flow.lines().enumerate() {
                    match entry.stages.get(i).map(|s| s.get()) {
                        None => outln!("{line}"),
                        Some(None) => outln!("{line} [未回収]"),
                        Some(Some((_, Some(sig)))) => outln!("{line} [signal {sig}]"),
                        Some(Some((code, None))) => outln!("{line} [exit {code}]"),
                    }?;
                }
            }
            _ => return Err("usage: timeline | flow [NUMBER]".into()),
        }
        Ok(())
    }
}
