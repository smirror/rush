//! 説明中のファイル参照は選択式の Kubernetes 設定更新だけ。名前探索は Tab に限る。
use crate::dispatch::{self, Target};
use crate::settings::{Aliases, Settings};
use rustyline::{
    Context, Helper,
    completion::Completer,
    hint::{Hint, Hinter},
    validate::Validator,
};
use std::time::{Duration, Instant};

const MAX_BYTES: usize = 4096;
const MAX_TOKENS: usize = 96;
const MAX_CANDIDATES: usize = 100;
const MAX_CHARS: usize = 120;
const LIMIT: &str = "上限超過のため省略";
mod color;
mod definitions;
mod toggle;
mod typed;
use definitions::{COMMANDS, Stream};
pub(crate) use toggle::ToggleCapture;
const MODES: &[&str] = &["600", "644", "700", "755"];
const PATH: &[&str] = &["./"];

pub struct Live {
    typed: typed::Candidates,
    functions: std::collections::BTreeSet<String>,
    // Earlier Enter lines of an unfinished block. None means over budget.
    prefix: Option<String>,
    budget: Duration,
    // None keeps unconfigured helpers offline. A configured helper reads
    // inherited PATH only for explicit Tab; unset/overridden PATH is final.
    path: Option<std::cell::OnceCell<String>>,
    home: Option<String>,
    kube: Option<crate::kube::View>,
    kube_color: bool,
    aliases: Aliases,
    suggest: bool,
    color: bool,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            typed: Default::default(),
            functions: Default::default(),
            prefix: Some(String::new()),
            budget: Duration::from_millis(5),
            path: None,
            home: None,
            kube: None,
            kube_color: false,
            aliases: Aliases::default(),
            suggest: false,
            color: false,
        }
    }
}

// Use the same continuation rules for the prompt and the editor. `} else {`
// leaves the depth unchanged; the language parser validates its placement.
pub(crate) fn block_depth(mut depth: usize, input: &str) -> usize {
    for part in input.lines().map(str::trim) {
        if part == "}" {
            depth = depth.saturating_sub(1);
        } else if part.ends_with(" {")
            && matches!(part.split_whitespace().next(), Some("if" | "for" | "fn"))
        {
            depth += 1;
        }
    }
    depth
}

impl Live {
    pub(crate) fn set_prefix(&mut self, source: &str) {
        self.prefix = (source.len() <= MAX_BYTES).then(|| source.to_owned());
    }

    fn check_edit(&self, input: &str) -> Result<(), String> {
        let Some(prefix) = &self.prefix else {
            return Err(LIMIT.into());
        };
        if prefix.len() + input.len() > MAX_BYTES {
            return Err(LIMIT.into());
        }
        // Preserve function scope and line numbers for both Enter and Ctrl+J.
        // Close open blocks for syntax checking only; never evaluate the prefix.
        let mut source = std::borrow::Cow::Borrowed(input);
        if !prefix.is_empty() {
            source = std::borrow::Cow::Owned(format!("{prefix}{input}"));
        }
        if source.contains('\n') && source.split_whitespace().nth(MAX_TOKENS).is_some() {
            return Err(LIMIT.into());
        }
        for _ in 0..block_depth(0, &source) {
            source.to_mut().push_str("\n}");
        }
        crate::language::check(&source, 0, crate::parser::check, &|name| {
            self.functions.contains(name)
        })
    }
}

impl Helper for Live {}
impl Validator for Live {}

// 右矢印で挿入するのは履歴の差分だけ。作用の説明は表示専用。
pub struct Explanation(String, Option<String>);

impl Hint for Explanation {
    fn display(&self) -> &str {
        &self.0
    }

    fn completion(&self) -> Option<&str> {
        self.1.as_deref()
    }
}

impl Hinter for Live {
    type Hint = Explanation;

    fn hint(&self, line: &str, pos: usize, ctx: &Context<'_>) -> Option<Explanation> {
        // Empty initial buffers have neither a command nor a history prefix.
        // A continuation can still require diagnostics about the prior lines.
        if line.is_empty() && self.prefix.as_deref() == Some("") {
            return None;
        }
        let start = Instant::now();
        let buffer = line;
        let multiline = line.contains('\n');
        let line = if multiline {
            line[..pos].rsplit('\n').next().unwrap_or_default()
        } else {
            line
        };
        // The session snapshot predates both Ctrl+J lines and unfinished
        // blocks from previous readline calls. Even an ordinary earlier call
        // may change aliases. Never execute it or assume its effects here.
        let pending = self.prefix.as_deref() != Some("") || buffer[..pos].contains('\n');
        let scan = self.scan(line, false, start);
        let mut text = match scan {
            Ok(Some(edit)) if pending && !line.trim().is_empty() => {
                format!(
                    "{}先行行が未確定: 実行先・作用・出力型は不明、stdin=不明{}",
                    edit.stage.redirect_warning().unwrap_or_default(),
                    edit.stage.redirects
                )
            }
            Ok(Some(edit)) => edit.summary,
            Ok(None) => String::new(),
            Err(Issue::Syntax(at, reason)) => {
                let column = line[..at].chars().count() + 1;
                format!("{column}文字目: {reason}")
            }
            Err(Issue::Limit) => LIMIT.into(),
        };
        if buffer.len() <= MAX_BYTES && start.elapsed() < self.budget && text != LIMIT {
            let input = if multiline { &buffer[..pos] } else { buffer };
            if let Err(reason) = self.check_edit(input) {
                let safe = reason.replace(char::is_control, " ");
                text = format!("{safe} {text}");
            }
        }
        let target = if pending || multiline {
            None
        } else {
            self.kube.as_ref().and_then(|view| {
                view.hint(line, &self.aliases, &self.functions, start + self.budget)
            })
        };
        if text.is_empty() && !self.suggest && target.is_none() {
            return None;
        }
        let mut hint = if text.is_empty() && target.is_none() {
            String::new()
        } else {
            String::from("  [未実行] ")
        };
        let mut remaining = MAX_CHARS;
        if let Some(target) = target {
            // Production names are bounded by the reader, not the explanation
            // budget. Allow wrapping rather than hiding the actual destination.
            let label = if target.production || target.text.chars().count() < MAX_CHARS {
                &target.text
            } else {
                "接続先不明（名前が長すぎます）"
            };
            if target.production && self.kube_color {
                hint.push_str("\x1b[1;31m");
                hint.push_str(label);
                hint.push_str("\x1b[0m");
            } else {
                hint.push_str(label);
            }
            hint.push(' ');
            remaining = remaining.saturating_sub(label.chars().count() + 1);
        }
        if start.elapsed() >= self.budget {
            hint.push_str(LIMIT);
        } else if let Some((end, _)) = text.char_indices().nth(remaining) {
            hint.push_str(&text[..end]);
            hint.push_str("…（部分表示）");
        } else {
            hint.push_str(&text);
        }
        let suffix = if self.suggest
            && !multiline
            && line.len() == pos
            && (2..=MAX_BYTES).contains(&pos)
            && !line.starts_with(char::is_whitespace)
        {
            (0..ctx.history_index())
                .rev()
                .take(100)
                .take_while(|_| start.elapsed() < self.budget)
                .find_map(|index| {
                    let item = ctx
                        .history()
                        .get(index, rustyline::history::SearchDirection::Reverse)
                        .ok()??;
                    let rest = item.entry.strip_prefix(line)?;
                    (!rest.is_empty() && rest.len() <= 120 && !rest.chars().any(char::is_control))
                        .then(|| rest.to_owned())
                })
        } else {
            None
        };
        if let Some(s) = &suffix {
            hint = format!("{s}  [履歴 →]{hint}");
        }
        (!hint.is_empty()).then_some(Explanation(hint, suffix))
    }
}

impl Completer for Live {
    type Candidate = String;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Self::Candidate>)> {
        let start = Instant::now();
        if line.len() > MAX_BYTES
            || !line.is_char_boundary(pos)
            || line[pos..].starts_with(|c| !boundary(c))
        {
            return Ok((pos, vec![]));
        }
        // Rustyline passes the entire buffer and expects an absolute byte
        // offset back. Only the current statement determines Tab candidates.
        let current = line[..pos].rsplit('\n').next().unwrap_or_default();
        if let Some(result) = self.typed.statement(current, pos) {
            return Ok(if start.elapsed() < self.budget {
                result
            } else {
                (pos, vec![])
            });
        }
        let Ok(Some(mut edit)) = self.scan(current, true, start) else {
            return Ok((pos, vec![]));
        };
        if let Some(name) = edit.stage.words.first() {
            let decision = self.decision(name);
            // Direct function arguments accept references, but not the
            // builtin's other completions when a function shadows its name.
            if decision.target == Target::Language
                || (decision.target == Target::Function
                    && (decision.replacement.is_some() || !edit.prefix.starts_with('$')))
            {
                return Ok((pos, vec![]));
            }
            edit.stage.expand(&decision);
        }
        if let Some((at, mut names)) = self.typed.argument(&edit, pos) {
            // In (command).field, ')' is a language delimiter before shell
            // expansion. Only offer argument fields that cannot close it.
            if edit.capture
                && crate::language::editing_command_with(current, &|name| {
                    self.functions.contains(name)
                })
                .is_some_and(|(command, _)| current[..current.len() - command.len()].ends_with('('))
            {
                names.retain(|name| !name.contains(')'));
            }
            return Ok((if names.is_empty() { pos } else { at }, names));
        }
        if matches!(edit.redirect, Some(("<<<", _))) {
            return Ok((pos, vec![]));
        }
        let choices = if edit.redirect.is_some() {
            PATH
        } else {
            edit.stage.choices(edit.prefix)
        };
        let mut matches: Vec<String> = choices
            .iter()
            .filter(|s| crate::completion::matches_name(s, edit.prefix))
            .map(|s| s.to_string())
            .collect();
        let first = edit.stage.words.first().map(String::as_str);
        if first.is_none() {
            matches.extend(
                self.aliases
                    .keys()
                    .chain(&self.functions)
                    .take_while(|_| start.elapsed() < self.budget)
                    .filter(|s| crate::completion::matches_name(s, edit.prefix))
                    .take(MAX_CANDIDATES)
                    .cloned(),
            );
        }
        if let Some(path) = &self.path
            && (first.is_none()
                || choices == PATH
                || (choices.is_empty() && !edit.prefix.starts_with('-')))
        {
            let path = path.get_or_init(|| std::env::var("PATH").unwrap_or_default());
            use crate::completion::Position;
            let position = match first {
                _ if edit.redirect.is_some() => Position::Redirect,
                None => Position::Command,
                Some(name) => Position::Argument {
                    home: self.home.as_deref(),
                    dirs_only: name == "cd",
                },
            };
            matches.extend(crate::completion::candidates(
                path,
                edit.prefix,
                position,
                start,
            ));
        }
        let mut seen = std::collections::HashSet::new();
        matches.retain(|name| seen.insert(name.clone()));
        crate::completion::rank(edit.prefix, &mut matches);
        matches.truncate(MAX_CANDIDATES);
        let start = if matches.is_empty() {
            pos
        } else {
            pos - edit.prefix.len()
        };
        Ok((start, matches))
    }
}

#[derive(Default)]
struct Edit<'a> {
    summary: String,
    stage: Stage,
    redirect: Option<(&'static str, usize)>,
    capture: bool,
    indirect_input: bool,
    pending_bindings: bool,
    // A statically rejected stage prevents the entire pipeline from starting.
    pipeline_start: usize,
    rejected: bool,
    pinned: bool,
    prefix: &'a str,
}

#[derive(Default)]
struct Stage {
    words: Vec<String>,
    quoted: [bool; 3],
    connected: bool,
    background: bool,
    // An unquoted expansion may supply options, operands or both. Never
    // infer actions or transfer types from the unexpanded token spelling.
    dynamic: Option<usize>,
    // Typed positions of `~` operands, whose expanded values are not yet known.
    home: Vec<usize>,
    redirects: String,
    overwrite: bool,
}

pub(crate) fn stream_kind(program: &str, args: &[String]) -> &'static str {
    if args.len() > MAX_TOKENS
        || args.iter().map(String::len).sum::<usize>() > MAX_BYTES
        || program.len() > MAX_BYTES
    {
        return "不明";
    }
    let stage = Stage {
        words: std::iter::once(program.to_owned())
            .chain(args.iter().cloned())
            .collect(),
        ..Default::default()
    };
    match stage.output() {
        Stream::Text => "テキスト",
        Stream::Json => "JSON",
        Stream::Gzip => "gzip",
        Stream::Unknown => "不明",
    }
}

enum Issue {
    Syntax(usize, &'static str), // UTF-8 バイト位置。表示時に文字位置へ変換する。
    Limit,
}

impl Live {
    pub fn configure(&mut self, settings: &Settings) {
        self.path = Some(settings.env.completion_path());
        self.home = settings.env.get("HOME");
        self.kube = (matches!(settings.prompt, crate::settings::Prompt::Starship)
            && settings.env.get("TERM").as_deref() != Some("dumb"))
        .then(|| crate::kube::View::new(settings));
        // Match the header even when syntax highlighting is disabled.
        self.kube_color = self.kube.is_some() && settings.env.get("NO_COLOR").is_none();
        self.color = settings.highlight
            && std::env::var_os("NO_COLOR").is_none()
            && std::env::var("TERM").as_deref() != Ok("dumb");
        self.aliases.clone_from(&settings.aliases);
        self.suggest = settings.suggest;
    }
    fn decision(&self, name: &str) -> dispatch::Decision<'_> {
        dispatch::resolve(name, &self.aliases, |n| self.functions.contains(n))
    }

    // Redirections belong to the stage, not to a recognized executable.
    // Every potentially runnable stage passes through here, even if the
    // function body, path or argument effects could not be classified.
    fn describe(&self, edit: &mut Edit<'_>, upstream: Option<Stream>) -> Stream {
        if edit.rejected {
            return Stream::Unknown;
        }
        let start = edit.summary.len();
        if let Some(warning) = edit.stage.redirect_warning() {
            edit.summary.push_str(warning);
        }
        match self.describe_command(edit, upstream, start) {
            Ok(stream) => {
                edit.summary.push_str(&edit.stage.redirects);
                stream
            }
            Err(message) => {
                edit.rejected = true;
                edit.summary.truncate(edit.pipeline_start);
                edit.summary.push_str(&message);
                Stream::Unknown
            }
        }
    }

    fn describe_command(
        &self,
        edit: &mut Edit<'_>,
        upstream: Option<Stream>,
        start: usize,
    ) -> Result<Stream, String> {
        let name = &edit.stage.words[0];
        if edit.pending_bindings {
            edit.summary
                .push_str("先行コマンドが未確定: 実行先・作用・出力型は不明");
            edit.indirect_input = true;
            return Ok(Stream::Unknown);
        }
        let mut decision = self.decision(name);
        if edit.pinned {
            if edit.stage.background {
                return Err(format!("pin: 実行不可（{}）", dispatch::PIN_USAGE));
            }
            if decision.target != Target::External {
                return Err("pin: 全段が外部コマンドの場合のみ・実行不可".into());
            }
        }
        if decision.target == Target::Function {
            // Decision::apply rejects alias targets that are functions, even
            // if their name would otherwise open a builtin wrapper such as pin.
            if decision.replacement.is_some() {
                return Err("別名の参照先は関数・実行不可".into());
            }
            if edit.stage.quoted[0] {
                return Err("関数名は直接指定が必要・実行不可".into());
            }
            edit.indirect_input |= upstream.is_none();
            edit.summary
                .push_str(&format!("関数 {name:?}（外部へ代行なし・作用不明）"));
            return Ok(Stream::Unknown);
        }
        if name.contains('/') && self.functions.contains(edit.stage.executable()) {
            edit.summary.push_str(&format!("外部パス {name:?}: "));
        }
        let typed_len = edit.stage.words.len();
        let alias = edit.stage.expand(&decision);
        // Only the first stage can wrap a pipeline in `pin`. Mirror Shell's
        // single additional expansion for the inner executable, not its args.
        let pin = decision.target == Target::Builtin
            && !edit.capture
            && upstream.is_none()
            && edit.stage.words[0] == "pin";
        let inner_alias = if pin {
            edit.pinned = true;
            dispatch::pin_usage(&edit.stage.words[1..], edit.stage.background)
                .map_err(|e| format!("pin: 実行不可（{e}）"))?;
            // Alias expansion only adds words before the typed operands.
            let home = |slot: usize| {
                edit.stage
                    .home
                    .iter()
                    .any(|&i| i + edit.stage.words.len() == slot + typed_len)
            };
            if home(2) {
                return Err(format!(
                    "pin: 実行不可（{}）",
                    crate::word::VALUE_AS_COMMAND
                ));
            }
            if home(1) || edit.stage.dynamic.is_some_and(|i| i < 3) {
                edit.summary.push_str("pin: 展開前のため実行先・作用不明");
                return Ok(Stream::Unknown);
            }
            self.typed
                .pin_slot(&edit.stage.words[1])
                .map_err(|e| format!("pin: 実行不可（{e}）"))?;
            edit.stage.words.drain(..2);
            decision = self.decision(&edit.stage.words[0]);
            if decision.target == Target::Language {
                return Err("pin: 言語操作は実行不可".into());
            }
            if decision.target == Target::Function {
                return Err("pin: 関数非対応・実行不可".into());
            }
            edit.stage.dynamic = edit.stage.dynamic.map(|i| i - 2);
            edit.stage.expand(&decision)
        } else {
            None
        };
        let stage = &edit.stage;
        let program = &stage.words[0];
        if decision.target == Target::Language {
            return Err("この位置で言語操作は実行不可".into());
        }
        if decision.target == Target::Builtin {
            let reason = if edit.capture || pin {
                Some("組み込みは捕捉不可")
            } else if upstream.is_some() || stage.connected || !stage.redirects.is_empty() {
                Some("組み込みは単独で指定してください")
            } else if program == "session"
                && (alias.is_some()
                    || stage.quoted[0]
                    || stage.quoted[1]
                    || stage.dynamic.is_some()
                    || !stage.home.is_empty()
                    || !matches!(&stage.words[1..],[verb,_] if matches!(verb.as_str(),"save"|"restore")))
            {
                Some("session save/restore は直接指定が必要")
            } else if program == "image"
                && stage.words.iter().any(|s| s == "--clipboard")
                && (alias.is_some()
                    || stage.quoted[0]
                    || stage.quoted[2]
                    || stage.words.len() != 3
                    || stage.words[2] != "--clipboard")
            {
                Some("image --clipboard は直接指定が必要")
            } else {
                None
            };
            if let Some(reason) = reason {
                edit.indirect_input = true;
                return Err(format!("{program}: 実行不可（{reason}）"));
            }
            if stage.dynamic.is_none() && stage.home.is_empty() {
                let args = &stage.words[1..];
                let valid = if crate::settings::directive(program) {
                    let cmd = crate::parser::Command {
                        program: program.clone(),
                        args: args.to_vec(),
                        literal_alias: alias.is_none()
                            && matches!(args, [spec] if spec.contains('=')),
                        ..Default::default()
                    };
                    Settings::prepare(&cmd, &self.aliases).map(drop)
                } else {
                    dispatch::action(program, args, true).and_then(|action| match action {
                        dispatch::Action::PinFrom(key, _) => self.typed.pin_slot(key),
                        dispatch::Action::Workspace if program == "image" => {
                            self.typed.pin_slot(&args[0])
                        }
                        _ => Ok(()),
                    })
                };
                if let Err(reason) = valid {
                    edit.indirect_input = true;
                    return Err(format!("{program}: 実行不可（{reason}）"));
                }
            }
        }
        if pin {
            if let Some(alias) = &alias {
                edit.summary.push_str(&format!("{alias} → "));
            }
            edit.summary.push_str("pin（結果を固定）: ");
        }
        if let Some(alias) = if pin { inner_alias } else { alias } {
            edit.summary
                .push_str(&format!("{alias} → {:?}: ", edit.stage.words[0]));
        }
        if program.contains('/') && dispatch::builtin_name(stage.executable()) {
            edit.summary
                .push_str(&format!("外部パス {program:?}: 作用不明"));
            return Ok(Stream::Unknown);
        }
        if let Some(warning) = edit.stage.command_warning() {
            edit.summary.insert_str(start, warning);
        }
        if let Some(input) = upstream {
            edit.summary.push_str(edit.stage.check(input));
        }
        edit.summary.push_str(&edit.stage.explain());
        Ok(edit.stage.output())
    }
    // 1 回の呼び出しで完結させる。次の編集に持ち越す仕事も結果もない。
    // None is not an empty command: values, comments and expression suffixes
    // must not offer the full command list or trigger PATH discovery.
    fn scan<'a>(
        &self,
        line: &'a str,
        tab: bool,
        start: Instant,
    ) -> Result<Option<Edit<'a>>, Issue> {
        if line.len() > MAX_BYTES {
            return Err(Issue::Limit);
        }
        if let Some(at) = line.find('\0') {
            return Err(Issue::Syntax(at, "NUL 文字は使えません"));
        }
        if line.trim_start().starts_with('#') {
            return Ok(None);
        }
        if let Some(operation) = crate::language::editing_job(line) {
            // Typed job completion runs before scan. Never fall back to an
            // alias, a command or a file for this language operation.
            return Ok((!tab).then(|| Edit {
                summary: operation.into(),
                ..Edit::default()
            }));
        }
        let Some((command, capture)) =
            crate::language::editing_command_with(line, &|name| self.functions.contains(name))
        else {
            return Ok(None);
        };
        // Never apply an edit to a prefix inside an already closed expression
        // when the cursor is in its .field() suffix or block delimiter.
        let offset = command.as_ptr() as usize - line.as_ptr() as usize;
        let condition = line[..offset].trim_matches([' ', '\t']) == "if";
        if tab && offset + command.len() != line.len() {
            return Ok(None);
        }
        let mut edit = Edit {
            capture,
            ..Edit::default()
        };
        let mut rest = command;
        let mut input_kind = "null";
        let mut upstream = None;
        let mut required = None;
        let mut tokens = 0;
        loop {
            rest = rest.trim_start_matches([' ', '\t']);
            if start.elapsed() >= self.budget {
                return Err(Issue::Limit);
            }
            if rest.is_empty() {
                break;
            }
            if tokens == MAX_TOKENS {
                return Err(Issue::Limit);
            }
            tokens += 1;
            let at = offset + command.len() - rest.len();
            if edit.redirect.is_none() && crate::word::unsupported_redirect(rest.chars(), condition)
            {
                return Err(Issue::Syntax(at, crate::word::UNSUPPORTED_REDIRECT));
            }
            let op = crate::word::redirect_prefix(rest, condition)
                .filter(|op| edit.redirect.is_none() || !op.starts_with(['1', '2', 'o']))
                .or_else(|| {
                    ["&&", "||", "|", "&", ";", "\n", "\r"]
                        .into_iter()
                        .find(|op| rest.starts_with(op))
                });
            if let Some(op) = op {
                if let Some((_, pos)) = edit.redirect {
                    return Err(Issue::Syntax(pos, "リダイレクト先が必要です"));
                }
                if edit.stage.words.is_empty() {
                    return Err(Issue::Syntax(at, "左側にコマンドが必要です"));
                }
                match op {
                    ";" | "\n" | "\r" => return Err(Issue::Syntax(at, "未対応の区切りです")),
                    "2>&1" => {
                        if rest[op.len()..].starts_with(|c| !boundary(c)) {
                            return Err(Issue::Syntax(at, "標準エラーの複製は 2>&1 のみです"));
                        }
                        edit.stage
                            .redirects
                            .push_str(" 2>&1（標準エラーを標準出力へ）");
                    }
                    "2>>" | "2>" | "1>>" | "1>" | "o>>" | "o>" | ">>" | ">" | "<" | "<<<" => {
                        if upstream.is_none() {
                            match op {
                                "<" => input_kind = "<file",
                                "<<<" => input_kind = "bytes",
                                _ => (),
                            }
                        }
                        // `1>` and `1>>` have exactly the effects of `>` and `>>`.
                        edit.redirect = Some((op.trim_start_matches('1'), at));
                    }
                    _ => {
                        if op == "&" && !rest[1..].trim_matches([' ', '\t']).is_empty() {
                            return Err(Issue::Syntax(at, "& は末尾に指定してください"));
                        }
                        if !tab {
                            edit.stage.connected = matches!(op, "|" | "&");
                            edit.stage.background = op == "&";
                            let output = self.describe(&mut edit, upstream);
                            if matches!(op, "&&" | "||")
                                && (matches!(
                                    edit.stage.words[0].as_str(),
                                    "alias" | "unalias" | "reload"
                                ) || edit.stage.dynamic == Some(0))
                            {
                                edit.pending_bindings = true;
                            }
                            upstream = (op == "|").then_some(output);
                            if !edit.rejected || upstream.is_none() {
                                edit.summary.push_str(&format!(" {op} "));
                            }
                            if upstream.is_none() {
                                edit.pipeline_start = edit.summary.len();
                                edit.pinned = false;
                                edit.rejected = false;
                            }
                        }
                        edit.stage = Stage::default();
                        required = (op != "&").then_some(at);
                    }
                }
                rest = &rest[op.len()..];
            } else {
                let atom = edit.redirect.is_none()
                    && !edit.stage.quoted[0]
                    && edit
                        .stage
                        .words
                        .first()
                        .is_some_and(|name| self.functions.contains(name));
                let (value, tail) = word(rest, at, atom)?;
                if tab && tail.is_empty() {
                    edit.prefix = rest;
                    break;
                }
                if let Some((op, _)) = edit.redirect.take() {
                    if value.is_empty() {
                        return Err(Issue::Syntax(at, "ファイル名が空です"));
                    }
                    edit.stage.overwrite |= matches!(op, ">" | "o>" | "2>");
                    let effect = match op {
                        "<" => "読取",
                        "<<<" => "バイト列入力",
                        ">>" | "o>>" | "2>>" => "追記",
                        _ => "上書き",
                    };
                    edit.stage
                        .redirects
                        .push_str(&format!(" {op} {value:?}（{effect}）"));
                } else {
                    if edit.stage.words.is_empty() && value.is_empty() {
                        return Err(Issue::Syntax(at, "コマンド名が空です"));
                    }
                    let raw = &rest[..rest.len() - tail.len()];
                    if let Some(quoted) = edit.stage.quoted.get_mut(edit.stage.words.len()) {
                        *quoted = raw != value;
                    }
                    // `~` operands remain paths, so literal-option warnings still apply.
                    if crate::parser::home_prefix(raw) && !edit.stage.words.is_empty() {
                        edit.stage.home.push(edit.stage.words.len());
                    }
                    if value == raw
                        && (value.starts_with(['$', '@'])
                            || value.starts_with("...$")
                            || value.contains(['*', '?']))
                    {
                        edit.stage.dynamic.get_or_insert(edit.stage.words.len());
                    }
                    edit.stage.words.push(value);
                    required = None;
                }
                rest = tail;
            }
        }
        if !tab {
            if let Some((_, pos)) = edit.redirect {
                return Err(Issue::Syntax(pos, "リダイレクト先が必要です"));
            }
            if let Some(pos) = required {
                return Err(Issue::Syntax(pos, "右側にコマンドが必要です"));
            }
            if let Some(name) = edit.stage.words.first() {
                // 単独の未定義コマンドに毎文字同じ注意を再描画しない。
                // 引用エラー、パイプの各段、転送先などの情報は省かない。
                if !edit.summary.is_empty()
                    || !edit.stage.redirects.is_empty()
                    || self.functions.contains(edit.stage.executable())
                    || self.aliases.contains_key(name)
                    || self.decision(name).target == Target::Language
                    || dispatch::builtin_name(edit.stage.executable())
                    || COMMANDS.contains(&edit.stage.executable())
                {
                    self.describe(&mut edit, upstream);
                }
            }
        }
        if !tab && capture {
            let input = if edit.indirect_input {
                "不明"
            } else {
                input_kind
            };
            let mut words = line.split_whitespace();
            let limits = if words.next() == Some("for") && words.nth(2) == Some("stream") {
                match words.next() {
                    Some("chunks") => format!(" [逐次: stdin={input}, バイト列 最大64 KiB/回]"),
                    Some("bytes" | "bytes0") => {
                        format!(" [逐次: stdin={input}, バイト列 1項目1 MiB]")
                    }
                    _ => format!(" [逐次: stdin={input}, 1項目1 MiB]"),
                }
            } else {
                format!(" [捕捉: stdin={input}, stdout/stderr 各8 MiB]")
            };
            if let Some((end, _)) = edit
                .summary
                .char_indices()
                .nth(MAX_CHARS - limits.chars().count() - 1)
            {
                edit.summary.truncate(end);
                edit.summary.push('…');
            }
            edit.summary.push_str(&limits);
        }
        Ok(Some(edit))
    }
}

fn boundary(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '|' | '&' | ';' | '<' | '>' | '\n' | '\r')
}

// 未完成の単語では、閉じていない引用符または末尾の \ の位置を返す。
fn word(input: &str, at: usize, atom: bool) -> Result<(String, &str), Issue> {
    // 長い通常語は 1 文字ずつ String に積まず、次の境界までまとめてコピーする。
    // ASCII の区切りと引用記号は UTF-8 の継続バイトに一致しない。
    if input.len() >= 64 {
        let end = input
            .bytes()
            .position(|c| {
                matches!(
                    c,
                    b' ' | b'\t'
                        | b'|'
                        | b'&'
                        | b';'
                        | b'<'
                        | b'>'
                        | b'\n'
                        | b'\r'
                        | b'\''
                        | b'"'
                        | b'\\'
                )
            })
            .unwrap_or(input.len());
        if end == input.len() || boundary(input.as_bytes()[end] as char) {
            return Ok((input[..end].to_owned(), &input[end..]));
        }
    }
    let mut chars = input.char_indices();
    let mut value = String::new();
    let mut quote = None;
    while let Some((i, ch)) = chars.next() {
        match (quote, ch) {
            (None, c) if boundary(c) => return Ok((value, &input[i..])),
            (None, '\'' | '"') => quote = Some((ch, at + i)),
            (Some((q, _)), c) if q == c => quote = None,
            (Some(('"', _)), '\\') if atom => value.push(ch),
            (None | Some(('"', _)), '\\') => {
                let (_, next) = chars
                    .next()
                    .ok_or(Issue::Syntax(at + i, "エスケープが未完成です"))?;
                if quote.is_some() && !matches!(next, '"' | '\\') {
                    value.push('\\');
                }
                value.push(next);
            }
            _ => value.push(ch),
        }
    }
    if let Some((_, pos)) = quote {
        return Err(Issue::Syntax(pos, "引用符が閉じていません"));
    }
    Ok((value, ""))
}

impl Stage {
    // Match known executables syntactically, without inspecting a path.
    fn executable(&self) -> &str {
        self.words[0].rsplit('/').next().unwrap_or_default()
    }

    fn expand(&mut self, decision: &dispatch::Decision<'_>) -> Option<String> {
        let replacement = decision.replacement?;
        if let Some(pos) = &mut self.dynamic {
            *pos += replacement.len() - 1;
        }
        self.words.splice(..1, replacement.iter().cloned()).next()
    }
    fn operands(&self) -> (&[String], &[String]) {
        let args = &self.words[1..];
        let mut n = 0;
        for arg in args {
            if !arg.starts_with('-') || arg == "-" {
                break;
            }
            n += 1;
            if arg == "--" {
                break;
            }
        }
        args.split_at(n)
    }

    fn choices(&self, prefix: &str) -> &'static [&'static str] {
        let Some(command) = self.words.first() else {
            return COMMANDS;
        };
        let (flags, args) = self.operands();
        let option = prefix.starts_with('-') && args.is_empty() && !flags.iter().any(|s| s == "--");
        match command.as_str() {
            "ls" if option => &["-a", "-l", "-la", "-lh", "-R", "--"],
            "grep" if option => &["-i", "-n", "-v", "-r", "-E", "--"],
            "cat" if option => &["-n", "--"],
            "curl" if option => &["--head", "--output", "--silent"],
            "chmod" if option => &["-R", "--"],
            "rm" if option => &["-i", "--"],
            "chmod" if args.is_empty() => MODES,
            "chmod" | "rm" | "cat" | "cd" | "ls" | "cp" | "mv" => PATH,
            _ => &[],
        }
    }

    fn explain(&self) -> String {
        let command = self.executable();
        let (_, args) = self.operands();
        match command {
            _ if self.dynamic.is_some() && command != "rm" => {
                format!("{command}: 展開前のため作用・出力型は不明")
            }
            _ if !self.understood_options() => format!("{command}: オプションの作用・出力型は不明"),
            "rm" | "chmod" => {
                let recursive = self.recursive();
                let scope = if recursive { "再帰" } else { "" };
                let (action, targets) = match (command, args.split_first()) {
                    ("rm", _) => match self.removal() {
                        Some(action) => (action.to_owned(), args),
                        None => return "rm: 作用・確認動作は不明".into(),
                    },
                    (_, Some((mode, paths))) => (permissions(mode), paths),
                    (_, None) => ("権限（8進数）".to_owned(), args),
                };
                if targets.is_empty() {
                    format!("{scope}{action} 対象: パスを指定")
                } else {
                    format!("{scope}{action} 対象: {targets:?}")
                }
            }
            "read" => "read: 標準入力待ちの可能性".into(),
            "jobs" => "jobs: ジョブ一覧".into(),
            "fg" => "fg: ジョブを再開".into(),
            "exit" => "exit: シェルを終了".into(),
            _ => self.common(command),
        }
    }
}

fn permissions(mode: &str) -> String {
    if !(3..=4).contains(&mode.len()) || !mode.bytes().all(|b| matches!(b, b'0'..=b'7')) {
        return "権限: 8進数3〜4桁で説明可能".into();
    }
    let bits = u16::from_str_radix(mode, 8).unwrap();
    let mut rwx = String::new();
    for (shift, special) in [(6, 's'), (3, 's'), (0, 't')] {
        let group = bits >> shift;
        rwx.push(if group & 4 != 0 { 'r' } else { '-' });
        rwx.push(if group & 2 != 0 { 'w' } else { '-' });
        rwx.push(match (bits & (1 << (9 + shift / 3)) != 0, group & 1 != 0) {
            (true, true) => special,
            (true, false) => special.to_ascii_uppercase(),
            (false, true) => 'x',
            _ => '-',
        });
    }
    format!("権限変更 {mode} → {rwx}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyline::history::DefaultHistory;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn preview(line: &str) -> String {
        let history = DefaultHistory::new();
        let hint = Live::default()
            .hint(line, line.len(), &Context::new(&history))
            .unwrap();
        assert_eq!(hint.completion(), None);
        hint.display().to_owned()
    }

    #[test]
    fn home_operands_keep_warnings_and_refusals() {
        for line in ["chmod -R 777 ~/tree", "sed -i s/a/b/ ~/file"] {
            assert_eq!(
                preview(line).replace("~/", ""),
                preview(&line.replace("~/", ""))
            );
        }
        assert!(preview("session save ~/state").contains("直接指定が必要"));
        assert!(preview("pin p ~/echo").contains("pin: 実行不可"));
        let mut live = Live::default();
        live.aliases
            .insert("save".into(), vec!["pin".into(), "p".into()]);
        let history = DefaultHistory::new();
        let line = "save ~/echo";
        let hint = live
            .hint(line, line.len(), &Context::new(&history))
            .unwrap();
        assert!(hint.display().contains("pin: 実行不可"));
    }

    #[test]
    fn inherited_path_is_lazy_but_session_overrides_are_final() {
        let mut live = Live::default();
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        let mut settings = Settings::default();
        live.configure(&settings);
        let _ = live.hint("echo hi", 7, &ctx);
        assert!(live.path.as_ref().unwrap().get().is_none());
        live.complete("ech", 3, &ctx).unwrap();
        assert!(live.path.as_ref().unwrap().get().is_some());
        for value in [Some("/example/bin"), None] {
            settings.env.set("PATH", value.map(str::to_owned)).unwrap();
            live.configure(&settings);
            assert_eq!(
                live.path.as_ref().unwrap().get().unwrap(),
                value.unwrap_or_default()
            );
        }
    }

    #[test]
    fn pending_bindings_invalidate_command_and_capture_hints() {
        let mut live = Live::default();
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        live.aliases
            .insert("write".into(), vec!["tee".into(), "-a".into()]);
        for (offset, buffer) in [
            (0, "fn tee path {\ncat <<< @rows\n}\nlet r = tee 'log'"),
            (0, "alias tee='cat'\nlet r = tee 'log'"),
            (0, "unalias write\nlet r = write log"),
            (0, "reload\nlet r = spawn write log"),
            (0, "alias jq='cat'\njq . | jq ."),
            (2, "let r = tee 'log'"),
        ] {
            live.set_prefix(if offset == 0 { "" } else { "if true {\ntrue\n" });
            let hint = live.hint(buffer, buffer.len(), &ctx).unwrap();
            assert!(
                hint.display().contains("stdin=不明"),
                "{buffer}: {}",
                hint.display()
            );
            for wrong in ["stdin=null", "表示と追記", "表示と上書き", "[JSON]"] {
                assert!(
                    !hint.display().contains(wrong),
                    "{buffer}: {}",
                    hint.display()
                );
            }
        }
        live.set_prefix("");
        let line = "let r = write log";
        let hint = live.hint(line, line.len(), &ctx).unwrap();
        assert!(hint.display().contains("表示と追記") && hint.display().contains("stdin=null"));
    }

    #[test]
    fn dynamic_arguments_do_not_imply_actions_or_types() {
        for (line, expected, absent) in [
            ("tee log", "表示と上書き", "表示と追記"),
            ("tee -a log", "表示と追記", "表示と上書き"),
            ("tee -ia log", "表示と追記", "表示と上書き"),
            ("gzip -t report.gz", "整合性検査", "ファイル変更"),
            ("gzip --test report.gz | jq .", "整合性検査", "型注意:"),
            ("gzip --list report.gz", "圧縮情報を表示", "ファイル変更"),
            (
                "gzip --unknown report.gz",
                "オプションの作用・出力型は不明",
                "ファイル変更",
            ),
            (
                "gzip -ct report.gz | jq .",
                "オプションの作用・出力型は不明",
                "型注意:",
            ),
            (
                "gzip report.gz -t",
                "オプションの作用・出力型は不明",
                "ファイル変更",
            ),
            ("gzip -dc report.gz", "展開出力", "ファイル変更"),
            ("gunzip -t report.gz", "整合性検査", "展開"),
            (
                "sort --unknown | wc",
                "オプションの作用・出力型は不明",
                "[テキスト]",
            ),
            (
                "ls | grep --unknown abc",
                "オプションの作用・出力型は不明",
                "[テキスト]",
            ),
            ("tee --append log", "表示と追記", "表示と上書き"),
            ("tee -- --append", "表示と上書き", "表示と追記"),
            ("tee --unknown log", "書き込み方法は不明", "表示と上書き"),
            ("tee -x log", "書き込み方法は不明", "表示と上書き"),
            ("tee log --append", "書き込み方法は不明", "表示と上書き"),
            ("jq . -r | jq .", "JSON を処理", "[JSON]"),
            ("tee '...$opts' log", "表示と上書き", "作用・出力型は不明"),
            ("tee ...$opts log", "作用・出力型は不明", "表示と上書き"),
            ("tee $flag log", "作用・出力型は不明", "表示と上書き"),
            ("tee @flag log", "作用・出力型は不明", "表示と上書き"),
            ("tee *.log", "作用・出力型は不明", "表示と上書き"),
            ("jq . | jq .", "[JSON]", "は不明"),
            ("jq -r . | jq .", "JSON を処理", "[JSON]"),
            ("jq ...$opts . | jq .", "作用・出力型は不明", "[JSON]"),
            ("jq . | jq ...$opts .", "作用・出力型は不明", "[JSON]"),
            ("gzip ...$opts | jq .", "作用・出力型は不明", "[型注意:"),
            ("pin p jq ...$opts . | jq .", "作用・出力型は不明", "[JSON]"),
            ("let r = cat <<< $data", "stdin=bytes", "stdin=null"),
            ("let r = cat < file", "stdin=<file", "stdin=null"),
            ("let r = cat", "stdin=null", "stdin=不明"),
        ] {
            let hint = preview(line);
            assert!(
                hint.contains(expected) && !hint.contains(absent),
                "{line}: {hint}"
            );
        }
    }

    #[test]
    fn descriptor_redirects_match_execution_syntax() {
        assert!(preview("echo x 1>out").contains(r#"> "out"（上書き）"#));
        assert!(preview("echo x 1>>out").contains(r#">> "out"（追記）"#));
        assert!(preview("echo x 3>out").contains(crate::word::UNSUPPORTED_REDIRECT));
    }

    #[test]
    fn octal_modes_and_literal_targets() {
        let chmod = preview("chmod -R 755 'src dir'");
        assert!(chmod.contains("再帰権限変更 755 → rwxr-xr-x"));
        assert!(chmod.contains("src dir"));
        assert!(preview("chmod 0644 f").contains("rw-r--r--"));
        assert!(preview("chmod 4755 f").contains("rwsr-xr-x"));
        assert!(preview("chmod 1770 f").contains("rwxrwx--T"));
        assert!(preview("chmod 888 f").contains("8進数"));
        let rm = preview(r#"rm -rf -- -d 'a | b' c\>d >log"#);
        assert!(
            rm.contains(r#"再帰削除（確認なし指定） 対象: ["-d", "a | b", "c>d"]"#),
            "{rm}"
        );
        assert!(rm.contains(r#"> "log"（上書き）"#));
        assert!(!preview("rm 'a\x1b[2J\n'").chars().any(char::is_control));
    }

    #[test]
    fn rm_confirmation_follows_expanded_option_order() {
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        let mut live = Live::default();
        live.aliases
            .insert("safe".into(), vec!["rm".into(), "-i".into()]);
        live.aliases
            .insert("force".into(), vec!["rm".into(), "-rf".into()]);
        for (line, action) in [
            ("rm -i -rf target", "再帰削除（確認なし指定）"),
            ("rm -rf -i target", "再帰削除（確認指定）"),
            ("rm -rif target", "再帰削除（確認なし指定）"),
            ("rm -Rfi target", "再帰削除（確認指定）"),
            ("safe -rf target", "再帰削除（確認なし指定）"),
            ("force -i target", "再帰削除（確認指定）"),
            ("safe -i target", "削除（確認指定）"),
            ("safe --force target", "削除（確認なし指定）"),
            ("force --interactive=always target", "再帰削除（確認指定）"),
            ("safe --interactive=never target", "削除（確認なし指定）"),
            ("rm -i --unknown target", "作用・確認動作は不明"),
            ("safe -I target", "作用・確認動作は不明"),
            ("safe $opts target", "作用・確認動作は不明"),
            ("safe target -rf", "作用・確認動作は不明"),
            ("safe -- -rf", "削除（確認指定）"),
            ("rm -rf -- -i", "再帰削除（確認なし指定）"),
        ] {
            let hint = live.hint(line, line.len(), &ctx).unwrap();
            let text = hint.display();
            if action.ends_with("不明") {
                assert!(
                    text.contains(action) && !text.contains("削除") && !text.contains("対象:"),
                    "{line}: {text}"
                );
            } else {
                assert!(text.contains(&format!("{action} 対象:")), "{line}: {text}");
            }
            assert!(
                !text.contains("（確認指定）") || action.contains("（確認指定）"),
                "{line}: {text}"
            );
        }
    }

    #[test]
    fn common_flags_and_pipe_types() {
        for (line, expected) in [
            ("ls", "一覧表示"),
            ("ls -la", "隠しファイルを含む・詳細"),
            ("grep -inv x", "不一致行を抽出・大小文字無視・行番号"),
            ("cat -n", "行番号"),
            ("curl -o file", "書き込み"),
            ("ls | grep foo", "[テキスト]"),
            ("gzip -c a | gunzip", "[gzip]"),
            ("gzip -c file | grep x", "型注意"),
            ("ls | gunzip", "型注意"),
        ] {
            assert!(preview(line).contains(expected), "{line}");
        }
        for line in [
            "cat x | grep x",
            "unknown | gunzip",
            "ls && gunzip",
            "ls > out | gunzip",
        ] {
            assert!(!preview(line).contains("型注意"));
        }
        assert!(!preview("ls '\x1b[2J'").chars().any(char::is_control));
    }

    #[test]
    fn expression_diagnostics_follow_language_boundaries() {
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        let mut live = Live::default();
        live.aliases
            .insert("safe".into(), vec!["rm".into(), "-i".into()]);
        live.aliases
            .insert("force".into(), vec!["rm".into(), "-rf".into()]);
        for (line, expected) in [
            ("let x = rm -rf victim", "再帰削除（確認なし指定）"),
            ("let job=spawn safe -rf victim", "再帰削除（確認なし指定）"),
            ("let res = (force -i victim).text()", "再帰削除（確認指定）"),
            (
                "let res = (./rm -rf 'a)b').status",
                "再帰削除（確認なし指定）",
            ),
            (
                r"let x = (cat a\)b | safe -rf victim).text()",
                "再帰削除（確認なし指定）",
            ),
            ("let x = (rm -r --unknown victim", "作用・確認動作は不明"),
            ("let x = (rm -r --help victim", "作用・確認動作は不明"),
            ("if /bin/rm -rf victim {", "再帰削除（確認なし指定）"),
            (
                "for x in (force -i victim).lines() {",
                "再帰削除（確認指定）",
            ),
        ] {
            let hint = live.hint(line, line.len(), &ctx).unwrap();
            let text = hint.display();
            let warning = if expected.ends_with("不明") {
                assert!(!text.contains("削除"), "{line}: {text}");
                "注意: 再帰指定あり"
            } else {
                "警告: 再帰削除"
            };
            assert!(
                text.contains(warning) && text.contains(expected),
                "{line}: {text}"
            );
        }
        for line in [
            "let x = 'rm -rf victim'",
            "let x = await job",
            "let x = (echo 'rm -rf victim').text()",
            "if x == 'rm -rf' {",
            "for x in values.lines() {",
            "let x = mystery victim",
        ] {
            assert!(
                live.hint(line, line.len(), &ctx)
                    .is_none_or(|h| !h.display().contains("警告:")),
                "{line}"
            );
        }
        assert!(preview("let rows = (gzip -c file | jq .).text()").contains("型注意: gzip → JSON"));
    }

    #[test]
    fn cd_rejects_extra_literal_arguments() {
        assert!(preview("cd a b").contains("実行不可（usage: cd [DIR]）"));
        for line in ["cd", "cd 'a b'", "cd ...$argv"] {
            assert!(!preview(line).contains("実行不可"), "{line}");
        }
    }

    #[test]
    fn pin_describes_the_inner_stage_and_its_output() {
        for (line, expected) in [
            (
                "pin result rm -rf target",
                "[警告: 再帰削除] pin（結果を固定）: 再帰削除（確認なし指定）",
            ),
            ("pin result /bin/rm -rf -i target", "再帰削除（確認指定）"),
            ("pin result ./rm -i -fr target", "再帰削除（確認なし指定）"),
            ("pin r gzip -c input | jq .", "[型注意: gzip → JSON]"),
            (
                "pin r find . -delete >out",
                "[警告: 検索結果を削除] [警告: 上書き]",
            ),
            ("pin r rm -i --unknown target", "確認動作は不明"),
            ("pin r", "実行不可（usage: pin NAME COMMAND ...）"),
        ] {
            let text = preview(line);
            assert!(text.contains(expected), "{line}: {text}");
        }
        assert!(!preview("pin rm echo -rf target").contains("再帰削除"));
    }

    #[test]
    fn git_global_options_do_not_supply_verbs() {
        let warning = "警告: 変更を破棄";
        let read = "状態・履歴・差分を表示";
        let unknown = "オプションの作用・出力型は不明";
        for (line, expected, excluded) in [
            ("git -C status reset --hard", warning, read),
            ("git -Cstatus reset --hard", warning, read),
            ("git -C status -C log -c x.y=z reset --hard", warning, read),
            (
                "git --git-dir status --work-tree=diff reset --hard",
                warning,
                read,
            ),
            ("git -C reset status", read, warning),
            ("git --no-pager -C reset log", read, warning),
            ("git --unknown status reset --hard", unknown, read),
            ("git -C", unknown, read),
            ("git -C status reset -- --hard", "Git 操作", warning),
            ("git ...$opts status reset --hard", "展開前", read),
        ] {
            let hint = preview(line);
            assert!(
                hint.contains(expected) && !hint.contains(excluded),
                "{line}: {hint}"
            );
        }
    }

    #[test]
    fn risk_and_type_diagnostics_are_conservative() {
        for (line, expected) in [
            ("rm -irf files", "警告: 再帰削除"),
            ("/bin/rm -rf target", "警告: 再帰削除"),
            ("./rm -rf target", "再帰削除（確認なし指定）"),
            ("../tools/chmod -R 777 x", "警告: 再帰権限変更"),
            ("/bin/ls | /usr/bin/grep a", "[テキスト]"),
            ("rm -f -i file", "確認指定"),
            ("chmod -R 777 x", "警告: 再帰権限変更"),
            ("find . -delete", "警告: 検索結果を削除"),
            ("git reset --hard", "警告: 変更を破棄"),
            ("echo x 2>err", "警告: 上書き"),
            ("if echo x o>out", "警告: 上書き"),
            ("if echo x | cat o>>log", "追記"),
            ("sed -i s/a/b/ f", "警告: 直接編集"),
            ("jq . | jq .", "[JSON]"),
            ("jq -r . | gzip -d", "型注意: テキスト"),
            ("gzip --stdout f | gzip --decompress", "[gzip]"),
            ("gzip -c f | jq .", "型注意: gzip → JSON"),
            ("gzip -c f | jq -R .", "型注意: gzip → テキスト"),
        ] {
            assert!(
                preview(line).contains(expected),
                "{line}: {}",
                preview(line)
            );
        }
        for line in [
            "rm -i -- -rf",
            "echo x >>log",
            "echo x o>>log",
            r"echo 'o>out' o\>file",
            "jq --unknown . | gunzip",
            "gzip -c f | jq -n .",
            "gzip -c f | grep x file",
            "gzip -c f | grep --binary x",
            "gzip -c f | jq . <in",
            "gzip --fake | jq .",
            "find . -name x",
        ] {
            let text = preview(line);
            assert!(
                !text.contains("警告:") && !text.contains("型注意:"),
                "{line}: {text}"
            );
        }
    }

    #[test]
    fn keeps_stage_effects_and_redirect_order() {
        let line = preview("curl x|mystery<input 2>>err|read >>out");
        for part in [
            "通信",
            "作用不明",
            "読取",
            "err",
            "標準入力待ち",
            "out",
            "追記",
        ] {
            assert!(line.contains(part), "{line}");
        }
        let order = preview("cat > out 2>&1 && read || rm f");
        assert!(order.find("out").unwrap() < order.find("2>&1").unwrap());
        assert!(order.contains("&& read") && order.contains("|| 削除"));
    }

    #[test]
    fn long_word_preserves_unicode_escaping_and_delimiters() {
        let value = "猫".repeat(32);
        for suffix in ["", " | grep cat", ">out", "&&ls"] {
            assert_eq!(
                word(&format!("{value}{suffix}"), 0, false).ok(),
                Some((value.clone(), suffix))
            );
        }
        assert!(word(&format!("{value}'"), 0, false).is_err());
        assert_eq!(
            word(&format!("{value}\\ a"), 0, false).ok(),
            Some((format!("{value} a"), ""))
        );
    }

    #[test]
    fn unfinished_syntax_points_to_the_opening_character() {
        for (line, message) in [
            ("rm 犬 'x", "6文字目: 引用符"),
            ("cat \\", "5文字目: エスケープ"),
            ("cat | ", "5文字目: 右側"),
            ("cat &&", "5文字目: 右側"),
            ("cat ||", "5文字目: 右側"),
            ("cat 2>> ", "5文字目: リダイレクト"),
            ("cat o>", "6文字目: リダイレクト"),
            ("if cat o>", "8文字目: リダイレクト"),
            ("cat > | rm", "5文字目: リダイレクト"),
        ] {
            assert!(preview(line).contains(message), "{line}");
        }
    }

    #[test]
    fn tab_uses_the_current_argument_type_and_byte_offset() {
        let live = Live::default();
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        let tab = |s: &str| live.complete(s, s.len(), &ctx).unwrap();
        let words = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(tab("猫|ch"), (4, words(&["chmod"])));
        assert_eq!(tab("chmod -R 7"), (9, words(&["700", "755"])));
        assert_eq!(tab("chmod 755 ."), (10, words(&["./"])));
        assert_eq!(tab("rm -"), (3, words(&["-i", "--"])));
        assert_eq!(tab("chmod >"), (7, words(&["./"])));
        assert_eq!(tab("chmod o>"), (8, words(&["./"])));
        assert_eq!(tab("chmod o>>."), (9, words(&["./"])));
        assert_eq!(tab("if chmod o>"), (11, words(&["./"])));
        assert!(tab("mystery 7").1.is_empty());
        assert!(tab("rm 'a|ch").1.is_empty());
        assert!(live.complete("chmod", 2, &ctx).unwrap().1.is_empty());
    }

    #[test]
    fn tab_is_line_local_but_replaces_at_a_buffer_byte_offset() {
        let live = Live::default();
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        for prior in [
            "",
            "echo 猫\n",
            "let x = (echo one).text()\n",
            "let x = 'one'\n",
        ] {
            for (prefix, token, suffix, expected) in [
                ("", "ch", "", "chmod"),
                ("", ",chmd", "\necho next", "chmod"),
                ("let x = spawn ", "ch", " | cat", "chmod"),
                ("echo 猫 >", ".", "\necho next", "./"),
            ] {
                let input = format!("{prior}{prefix}{token}{suffix}");
                let pos = input.len() - suffix.len();
                let (start, candidates) = live.complete(&input, pos, &ctx).unwrap();
                assert_eq!(start, prior.len() + prefix.len(), "{input:?}");
                assert_eq!(candidates, [expected], "{input:?}");
            }
            for input in [
                "let x = 'abc",
                "let x = \"ch",
                "let x = 'abc'",
                "let x = (echo ch).text()",
                "let x = (echo ch).te",
                "let x = $val",
                "let x = await job",
                "if x == ch",
                "fn ch",
                "for x in list",
                "cat 'ch",
                "cat \"ch",
                "# ch",
                ",zzzxq",
            ] {
                let line = format!("{prior}{input}");
                assert_eq!(
                    live.complete(&line, line.len(), &ctx).unwrap(),
                    (line.len(), vec![]),
                    "{line:?}"
                );
            }
        }
    }

    #[test]
    fn cancels_over_budget_work_and_marks_shortened_results() {
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        let expired = Live {
            budget: Duration::ZERO,
            ..Live::default()
        };
        assert!(
            expired
                .hint("rm old", 6, &ctx)
                .unwrap()
                .display()
                .contains(LIMIT)
        );
        assert!(expired.complete("ch", 2, &ctx).unwrap().1.is_empty());
        for line in ["x".repeat(MAX_BYTES + 1), "a ".repeat(MAX_TOKENS + 1)] {
            assert!(preview(&line).contains(LIMIT));
            assert!(
                Live::default()
                    .complete(&line, line.len(), &ctx)
                    .unwrap()
                    .1
                    .is_empty()
            );
        }
        let partial = preview(&format!("rm {} end", "猫".repeat(200)));
        assert!(partial.ends_with("…（部分表示）"));
        assert!(!partial.contains("end"));
    }

    #[test]
    fn editing_replaces_or_clears_the_whole_hint() {
        let live = Live::default();
        let history = DefaultHistory::new();
        let ctx = Context::new(&history);
        assert!(
            live.hint("rm old", 6, &ctx)
                .unwrap()
                .display()
                .contains("old")
        );
        let next = live.hint("rm new", 3, &ctx).unwrap();
        assert!(next.display().contains("new") && !next.display().contains("old"));
        assert!(live.hint("", 0, &ctx).is_none());
        assert!(live.hint("mystery argument", 16, &ctx).is_none());
        assert!(preview("mystery >out").contains("上書き"));
    }

    #[test]
    fn typing_does_not_start_a_program_modify_targets_or_open_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name| dir.path().join(name);
        let victim = path("victim");
        fs::write(&victim, "untouched").unwrap();
        let mode = fs::metadata(&victim).unwrap().permissions().mode();
        let probe = path("probe");
        fs::write(
            &probe,
            format!("#!/bin/sh\n: > '{}'\n", path("ran").display()),
        )
        .unwrap();
        fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
        let file = victim.display();
        for line in [
            format!("rm -f '{file}'"),
            format!("chmod 000 '{file}'"),
            format!("'{}' | cat > '{file}'", probe.display()),
            format!(
                "curl x | read | '{}' >> '{}'",
                probe.display(),
                path("out").display()
            ),
        ] {
            let history = DefaultHistory::new();
            let _ = Live::default().hint(&line, line.len(), &Context::new(&history));
        }
        assert!(!path("ran").exists() && !path("out").exists());
        assert_eq!(fs::metadata(&victim).unwrap().permissions().mode(), mode);
        assert_eq!(fs::read(&victim).unwrap(), b"untouched");
    }
}
