//! A stream owns its producer, which runs out of the terminal's process group.
//! The interpreter drives the reader; backpressure is the kernel pipe's job.
use super::{INTERRUPTED, Inputs, Shell, builtin};
use crate::{
    language::{Outcome, RecordMode, Records, Variables},
    parser,
    runtime::{self, Job, Mode, State},
    timeline::Destination,
};
use nix::{
    errno::Errno,
    poll::{PollFd, PollFlags, poll},
};
use std::{
    io::{self, BufRead, BufReader, PipeReader},
    os::fd::AsFd,
    sync::atomic::Ordering,
};

const MAX_ITEM: usize = 1024 * 1024;
struct Producer {
    reader: BufReader<PipeReader>,
    job: Job,
    entry: u64,
    _files: Inputs,
}

pub(super) fn open(
    shell: &mut Shell,
    line: &str,
    vars: &Variables,
) -> Result<Box<dyn Records>, String> {
    let (plan, files) = shell.resolve(
        parser::capture(line, &|name| vars.has_function(name))?,
        vars,
    )?;
    if plan.commands.iter().any(builtin) {
        return Err("stream には外部パイプラインが必要です".into());
    }
    let (read, write) = io::pipe().map_err(|e| e.to_string())?;
    let job = runtime::launch(
        &plan.commands,
        &shell.settings.env,
        line,
        Mode::Stream,
        Some(&(write, None)),
        |_, _| Ok(None),
        |_| Ok(()),
    )
    .map_err(|e| e.to_string())?;
    let entry = shell
        .timeline
        .begin(&plan, Mode::Background, Destination::Stream);
    shell.timeline.track(&job);
    shell.timeline.finish(entry, 0, Some(shell.next_id));
    shell.next_id += 1;
    Ok(Box::new(Producer {
        reader: BufReader::with_capacity(64 * 1024, read),
        job,
        entry,
        _files: files,
    }))
}

fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed) != 0
}

impl Records for Producer {
    fn next(&mut self, mode: RecordMode) -> Result<Option<Vec<u8>>, String> {
        let mut item = Vec::new();
        loop {
            if interrupted() {
                return Ok(None);
            }
            if self.job.state() == State::Stopped {
                return Err("stream: 送信側が停止しました".into());
            }
            if self.reader.buffer().is_empty() {
                let mut fds = [PollFd::new(
                    self.reader.get_ref().as_fd(),
                    PollFlags::POLLIN,
                )];
                match poll(&mut fds, 25u16) {
                    Ok(0) | Err(Errno::EINTR) => continue,
                    Err(e) => return Err(e.to_string()),
                    Ok(_) => (),
                }
            }
            let buf = self.reader.fill_buf().map_err(|e| e.to_string())?;
            if buf.is_empty() {
                if item.is_empty() {
                    return Ok(None);
                }
                break;
            }
            let delimiter = match mode {
                RecordMode::Chunks => {
                    // Return immediately on the first available block. Do not
                    // wait for the buffer to fill or invent a record boundary.
                    item.extend_from_slice(buf);
                    self.reader.consume(item.len());
                    break;
                }
                RecordMode::Lines | RecordMode::Bytes => b'\n',
                RecordMode::Paths0 | RecordMode::Bytes0 => 0,
            };
            let end = buf.iter().position(|&b| b == delimiter);
            let n = end.unwrap_or(buf.len());
            if item.len() + n > MAX_ITEM {
                return Err("stream: 1項目は1 MiBまでです".into());
            }
            item.extend_from_slice(&buf[..n]);
            self.reader.consume(n + usize::from(end.is_some()));
            if end.is_some() {
                if matches!(mode, RecordMode::Lines) && item.last() == Some(&b'\r') {
                    item.pop();
                }
                break;
            }
        }
        Ok(Some(item))
    }

    fn finish(mut self: Box<Self>, cancel: bool) -> (u64, Outcome) {
        let result = match self.job.finish_managed(cancel, interrupted) {
            Ok(code) => Outcome::completed(code, self.job.final_signal()),
            Err(e) => {
                eprintln!("rush: stream: {e}");
                Outcome::status(1)
            }
        };
        (self.entry, result)
    }
}
