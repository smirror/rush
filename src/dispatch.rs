//! Pure name resolution shared by evaluation, editor hints, Tab and Alt-L.
//! No PATH access. An alias substitutes tokens once, never source code.
use crate::{
    parser::Command,
    settings::{self, Aliases},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Language,
    Function,
    Builtin,
    External,
}

pub fn builtin_name(name: &str) -> bool {
    settings::directive(name)
        || matches!(
            name,
            "exit"
                | "cd"
                | "timeline"
                | "flow"
                | "reload"
                | "dirs"
                | "jump"
                | "jobs"
                | "fg"
                | "bg"
                | "wait"
                | "image"
                | "compare"
                | "unpin"
                | "recall"
                | "view"
                | "session"
                | "table"
                | "pins"
                | "pin"
                | "pin-from"
        )
}

pub fn classify(name: &str, function: impl Fn(&str) -> bool) -> Target {
    if matches!(name, "await" | "cancel" | "try:" | "return") {
        Target::Language
    } else if function(name) {
        Target::Function
    } else if builtin_name(name) {
        Target::Builtin
    } else {
        Target::External
    }
}

/// The wrapper applies to the whole pipeline. The last stage owns `&` in
/// the editor; execution already knows the flag when resolving the head.
pub const PIN_USAGE: &str = "usage: pin NAME COMMAND ...";

pub fn pin_usage(args: &[String], background: bool) -> Result<(), &'static str> {
    if background || args.len() < 2 || args[1].is_empty() {
        Err(PIN_USAGE)
    } else {
        Ok(())
    }
}

pub struct Decision<'a> {
    pub target: Target,
    pub replacement: Option<&'a [String]>,
}

pub fn resolve<'a>(
    name: &str,
    aliases: &'a Aliases,
    function: impl Fn(&str) -> bool,
) -> Decision<'a> {
    let mut target = classify(name, &function);
    let replacement = match target {
        Target::Language | Target::Function => None,
        _ => aliases.get(name).map(Vec::as_slice),
    };
    if let Some(words) = replacement {
        target = classify(&words[0], function);
    }
    Decision {
        target,
        replacement,
    }
}

impl Decision<'_> {
    pub fn apply(&self, cmd: &mut Command) -> Result<(), String> {
        if matches!(self.target, Target::Language | Target::Function) {
            return Err(format!(
                "{}: この位置で関数や待機処理は使えません。外部コマンドはパスを明示してください",
                cmd.program
            ));
        }
        if let Some(words) = self.replacement {
            cmd.literal_alias = false;
            cmd.clipboard_request = false;
            cmd.session_request = false;
            cmd.program.clone_from(&words[0]);
            if let Some(pos) = &mut cmd.first_list {
                *pos += words.len() - 1;
            }
            cmd.args.splice(0..0, words[1..].iter().cloned());
        }
        Ok(())
    }
}
