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

// Parse literal arguments once, before producing either a hint or an
// effect. State-dependent checks (job existence, file contents, etc.) stay
// in the executor. The editor must never look them up by doing I/O.
pub enum Action<'a> {
    Cd(Option<&'a String>),
    PinFrom(&'a str, &'a str),
    Timeline,
    Reload,
    Dirs,
    Jump(&'a str),
    Exit(Option<i32>),
    Jobs,
    Job(&'a str, usize),
    Workspace,
}

pub fn action<'a>(
    name: &'a str,
    args: &'a [String],
    interactive: bool,
) -> Result<Action<'a>, String> {
    use Action::*;
    Ok(match (name, args) {
        ("cd", [] | [_]) => Cd(args.first()),
        ("cd", _) => return Err("usage: cd [DIR]".into()),
        ("pin-from", [key, field]) => PinFrom(key, field),
        ("pin-from", _) => return Err("usage: pin-from NAME RESULT.stdout|RESULT.stderr".into()),
        ("timeline" | "flow", []) => Timeline,
        ("flow", [number]) if number.parse::<u64>().is_ok() => Timeline,
        ("flow", [_]) => return Err("usage: flow [NUMBER]".into()),
        ("timeline" | "flow", _) => return Err("usage: timeline | flow [NUMBER]".into()),
        ("reload", []) if interactive => Reload,
        ("reload", _) => return Err("usage: reload (対話専用)".into()),
        ("dirs", []) => Dirs,
        ("jump", [query]) => Jump(query),
        ("dirs" | "jump", _) => return Err("usage: dirs | jump NUMBER|TEXT".into()),
        ("exit", _) => Exit(
            args.first()
                // Check the 0..=255 range before widening to the status type.
                .map(|v| v.parse::<u8>().map(i32::from))
                .transpose()
                .map_err(|_| "usage: exit [status] (0..255)")?,
        ),
        ("jobs", _) => Jobs,
        ("fg" | "bg" | "wait", _) => {
            let id = args
                .first()
                .and_then(|s| s.trim_start_matches('%').parse().ok())
                .ok_or_else(|| format!("usage: {name} ID"))?;
            Job(name, id)
        }
        ("pins", []) | ("recall" | "unpin", [_]) | ("compare", [_, _]) => Workspace,
        ("compare" | "view", [flag, _, _]) if flag == "--side" => Workspace,
        ("table", [_, fmt]) if matches!(fmt.as_str(), "csv" | "json") => Workspace,
        ("session", [verb, _]) if matches!(verb.as_str(), "save" | "restore") => Workspace,
        ("view", [_, scale])
            if scale
                .parse::<u32>()
                .is_ok_and(|pct| (25..=200).contains(&pct)) =>
        {
            Workspace
        }
        ("image", [_, path]) if path != "--base64" => Workspace,
        ("image", [_, flag, _]) if flag == "--base64" => Workspace,
        ("image", _) => {
            return Err(
                "usage: image NAME PATH | image NAME --base64 DATA | image NAME --clipboard".into(),
            );
        }
        ("table", _) => return Err("usage: table NAME json|csv".into()),
        ("session", _) => return Err("usage: session save|restore PATH（直接指定）".into()),
        ("view", _) => return Err("usage: view NAME 25..200 | view --side LEFT RIGHT".into()),
        ("compare", _) => return Err("usage: compare [--side] LEFT RIGHT".into()),
        ("unpin" | "recall", _) => return Err(format!("usage: {name} NAME")),
        ("pins", _) => return Err("usage: pins".into()),
        _ => return Err(format!("未対応の組み込み: {name}")),
    })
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
            for pos in &mut cmd.values {
                *pos += words.len() - 1;
            }
            cmd.args.splice(0..0, words[1..].iter().cloned());
        }
        Ok(())
    }
}
