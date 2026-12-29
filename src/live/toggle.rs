//! Alt-L changes the editor buffer only. Never expand words or inspect paths.
use crate::{dispatch, language, parser, settings};
use rustyline::{Cmd, ConditionalEventHandler, Event, EventContext, Movement};

pub(crate) struct ToggleCapture {
    pub aliases: settings::Aliases,
    pub functions: Vec<String>,
}

const PREFIX: &str = "let r = ";

impl ToggleCapture {
    fn toggle(&self, line: &str) -> Option<String> {
        if line.len() > super::MAX_BYTES || line.contains(['\r', '\n']) {
            return None;
        }
        let body = line.strip_prefix(PREFIX).unwrap_or(line);
        let head = body.split_whitespace().next()?;
        if head.starts_with('#')
            || matches!(
                head,
                "let"
                    | "try:"
                    | "if"
                    | "for"
                    | "fn"
                    | "else"
                    | "spawn"
                    | "await"
                    | "cancel"
                    | "{"
                    | "}"
            )
            || body.ends_with(" {")
            || body.trim_end() != body
            || self.functions.iter().any(|name| name == head)
        {
            return None;
        }
        let wrapped = format!("{PREFIX}{body}");
        if wrapped.len() > super::MAX_BYTES
            || language::editing_command(&wrapped) != Some((body.trim_start(), true))
        {
            return None;
        }
        let plan = parser::capture(body, &|_| false).ok()?;
        let plan = plan.resolve(false, Ok).ok()?;
        // Don't add a capture if the preview would omit its stdin and limits.
        // Count pipes, words and redirects just as Live::scan does.
        let mut tokens = plan.commands.len() - 1;
        for cmd in plan.commands {
            tokens += 1 + cmd.args.len() + 2 * usize::from(cmd.bytes.is_some());
            for redirect in &cmd.redirects {
                tokens += if matches!(redirect, parser::Redirect::MergeError) {
                    1
                } else {
                    2
                };
            }
            if line == body && tokens > super::MAX_TOKENS {
                return None;
            }
            let d = dispatch::resolve(&cmd.program, &self.aliases, |name| {
                self.functions.iter().any(|n| n == name)
            });
            if d.target != dispatch::Target::External
                || cmd.program.starts_with(['@', '$'])
                || d.replacement.is_some_and(|w| w[0].starts_with(['@', '$']))
            {
                return None;
            }
        }
        Some(if line == body {
            wrapped
        } else {
            body.to_owned()
        })
    }
}

impl ConditionalEventHandler for ToggleCapture {
    fn handle(&self, _: &Event, _: usize, _: bool, ctx: &EventContext<'_>) -> Option<Cmd> {
        Some(match self.toggle(ctx.line()) {
            Some(text) => Cmd::Replace(Movement::WholeBuffer, Some(text)),
            None => Cmd::Noop,
        })
    }
}
