pub use crate::word::Word;
use crate::word::{STDERR_MERGE_ONLY, UNSUPPORTED_REDIRECT, delimiter, unsupported_redirect};
use std::{fmt, iter::Peekable, path::PathBuf, str::Chars};

#[derive(Debug, PartialEq, Eq)]
pub enum Redirect<T = String> {
    Input(T),
    Output { path: T, append: bool, stderr: bool },
    MergeError,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ByteInput {
    Name(String),
    Data(std::sync::Arc<[u8]>),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Command<T = String> {
    pub program: T,
    pub args: Vec<T>,
    pub invocation: Option<std::sync::Arc<[u8]>>,
    // First argv position supplied by a list, before any wrapper consumes it.
    // Even a list of length one must not become an executable name.
    pub first_list: Option<usize>,
    // argv positions that came from a variable or a pin. A wrapper such as
    // `pin NAME COMMAND` must not take its command from them.
    pub values: Vec<usize>,
    // 展開後の argv だけではファイル名と明示操作を区別できない。
    pub literal_alias: bool,
    pub clipboard_request: bool,
    pub session_request: bool,
    pub redirects: Vec<Redirect<T>>,
    pub bytes: Option<ByteInput>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Gate {
    #[default]
    Always,
    Success,
    Failure,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pipeline<T = String> {
    pub gate: Gate,
    pub commands: Vec<Command<T>>,
    pub background: bool,
}

impl Word {
    fn resolve(
        self,
        expand: &mut impl FnMut(String) -> Result<String, String>,
    ) -> Result<String, String> {
        if self.literal {
            Ok(self.value)
        } else {
            expand(self.value)
        }
    }
}

// 構文は行全体を先に検証し、値の展開は短絡判定を通過した段だけで行う。
impl Pipeline<Word> {
    pub fn resolve(
        self,
        files: bool,
        expand: impl FnMut(String) -> Result<String, String>,
    ) -> Result<Pipeline, String> {
        self.resolve_parts(None, files, expand, |name| Ok(vec![format!("...${name}")]))
    }

    // Command execution supplies HOME so ordinary arguments may name it with `~`.
    pub(crate) fn resolve_parts(
        self,
        home: Option<&dyn Fn() -> Option<String>>,
        files: bool,
        mut expand: impl FnMut(String) -> Result<String, String>,
        spread: impl Fn(&str) -> Result<Vec<String>, String>,
    ) -> Result<Pipeline, String> {
        let mut commands = Vec::with_capacity(self.commands.len());
        for cmd in self.commands {
            // Only source syntax, never an expanded or forwarded value, may
            // request parsing the legacy alias NAME='command args' mini-language.
            let literal_alias = cmd.program.value == "alias"
                && matches!(&cmd.args[..], [spec] if spec.value.split_once('=').is_some_and(|(name,_)| crate::language::identifier(name).is_ok()) && (spec.literal || !spec.value.contains(['*','?'])));
            let clipboard_request = !cmd.program.literal
                && cmd.program.value == "image"
                && matches!(&cmd.args[..], [_, flag] if !flag.literal && flag.value=="--clipboard");
            let session_request = !cmd.program.literal
                && cmd.program.value == "session"
                && matches!(&cmd.args[..], [verb,path] if !verb.literal && matches!(verb.value.as_str(),"save"|"restore") && !home_prefix(&path.source) && (path.literal || (!path.value.contains(['*','?']) && !path.value.starts_with(['@','$']) && !path.value.starts_with("...$"))));
            let program = cmd.program.resolve(&mut expand)?;
            if program.is_empty() {
                return Err("コマンド名が空です".into());
            }
            let mut args = Vec::new();
            let mut first_list = None;
            let mut values = Vec::new();
            for arg in cmd.args {
                let root = match home {
                    Some(home) if home_prefix(&arg.source) => Some(home_directory(home())?),
                    _ => None,
                };
                if !arg.literal && arg.value.starts_with("...$") {
                    // Already values: no second pass through glob, pin or variable expansion.
                    first_list.get_or_insert(args.len());
                    args.extend(spread(&arg.value[4..])?);
                } else if files
                    && !arg.literal
                    && arg.value.contains(['*', '?'])
                    && !arg.value.starts_with(['$', '@'])
                {
                    first_list.get_or_insert(args.len());
                    let start = args.len();
                    expand_files(root.as_deref(), &arg.value, &mut args)?;
                    if root.is_some() {
                        values.extend(start..args.len());
                    }
                } else if let Some(root) = root {
                    // HOME is data: post-dispatch guards must not let it name a command.
                    values.push(args.len());
                    let suffix = &arg.value[1..];
                    args.push(if suffix.is_empty() {
                        root
                    } else {
                        format!("{}{suffix}", root.trim_end_matches('/'))
                    });
                } else {
                    if arg.is_value() {
                        values.push(args.len());
                    }
                    args.push(arg.resolve(&mut expand)?);
                }
            }
            let mut redirects = Vec::new();
            for r in cmd.redirects {
                redirects.push(match r {
                    Redirect::Input(path) => Redirect::Input(path.resolve(&mut expand)?),
                    Redirect::Output {
                        path,
                        append,
                        stderr,
                    } => Redirect::Output {
                        path: path.resolve(&mut expand)?,
                        append,
                        stderr,
                    },
                    Redirect::MergeError => Redirect::MergeError,
                });
            }
            commands.push(Command {
                invocation: cmd.invocation,
                first_list,
                values,
                literal_alias,
                bytes: cmd.bytes,
                clipboard_request,
                session_request,
                program,
                args,
                redirects,
            });
        }
        Ok(Pipeline {
            commands,
            gate: self.gate,
            background: self.background,
        })
    }
}

// Check the source, not the cooked value: only a bare leading `~` or `~/` names HOME.
// Quoting or escaping either prefix character keeps it literal.
pub(crate) fn home_prefix(source: &str) -> bool {
    source == "~" || source.starts_with("~/")
}

// Validate HOME only when an argument of a command about to run needs it.
fn home_directory(home: Option<String>) -> Result<String, String> {
    let home = home
        .filter(|home| !home.is_empty())
        .ok_or("~: HOME が未設定または空です")?;
    if !std::path::Path::new(&home).is_dir() {
        return Err(format!(
            "~: HOME が実在するディレクトリではありません: {home:?}"
        ));
    }
    if home.starts_with('/') {
        return Ok(home);
    }
    std::path::absolute(&home)
        .map_err(|e| format!("~: HOME を解決できません: {e}"))?
        .into_os_string()
        .into_string()
        .map_err(|_| "~: HOME の解決先が UTF-8 ではありません".into())
}

// 確定後の未引用引数だけが対象。変数の値や固定結果をパターンとして再解釈しない。
fn expand_files(root: Option<&str>, pattern: &str, args: &mut Vec<String>) -> Result<(), String> {
    if pattern.contains("**") {
        return Err("再帰 glob (**) は未対応です".into());
    }
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: true,
    };
    // A HOME root is a literal path: only the written suffix is a pattern.
    let base = PathBuf::from(root.unwrap_or(if pattern.starts_with('/') { "/" } else { "" }));
    let parts = pattern
        .split('/')
        .filter(|s| !s.is_empty())
        .skip(usize::from(root.is_some()))
        .map(glob::Pattern::new)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let before = args.len();
    // glob_with synthesizes . and .., even in intermediate directories. Match
    // real directory entries instead; only literal components may select a parent.
    let mut pending = vec![(base, parts.as_slice())];
    while let Some((mut path, rest)) = pending.pop() {
        if let Some((part, tail)) = rest.split_first() {
            if !part.as_str().contains(['*', '?', '[']) {
                path.push(part.as_str());
                pending.push((path, tail));
                continue;
            }
            let dir = if path.as_os_str().is_empty() {
                std::path::Path::new(".")
            } else {
                &path
            };
            if !dir.is_dir() {
                continue;
            }
            let start = pending.len();
            for entry in std::fs::read_dir(dir).map_err(|e| format!("glob: {dir:?}: {e}"))? {
                let name = entry.map_err(|e| e.to_string())?.file_name();
                if let Some(name) = name.to_str()
                    && (!name.starts_with('.') || part.as_str().starts_with('.'))
                    && part.matches_with(name, options)
                {
                    pending.push((path.join(name), tail));
                }
            }
            pending[start..].sort_unstable_by(|a, b| b.0.cmp(&a.0));
            continue;
        }
        if path.symlink_metadata().is_err() || (pattern.ends_with('/') && !path.is_dir()) {
            continue;
        }
        if args.len() - before >= 4096 {
            return Err("glob の一致数は 4096 件までです".into());
        }
        args.push(
            path.into_os_string()
                .into_string()
                .map_err(|_| "glob: UTF-8 以外の名前です")?,
        );
    }
    if args.len() == before {
        return Err(format!("glob: 一致するファイルがありません: {pattern:?}"));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Incomplete(&'static str),
    Invalid(&'static str),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Incomplete(reason) => write!(f, "入力が未完成です: {reason}"),
            Self::Invalid(reason) => write!(f, "構文エラー: {reason}"),
        }
    }
}

type Input<'a> = Peekable<Chars<'a>>;
fn skip_space(input: &mut Input) {
    while input.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
}

/// 隣接する引用部分も一つの引数。展開結果を構文として再解釈しない。
fn word(input: &mut Input, atom: bool) -> Result<Word, ParseError> {
    crate::word::scan(input, atom, delimiter).map_err(ParseError::Incomplete)
}

fn redirect(input: &mut Input, stderr: bool) -> Result<Redirect<Word>, ParseError> {
    let output = input.next() == Some('>');
    if stderr && input.next_if_eq(&'&').is_some() {
        if input.next() != Some('1') || input.peek().is_some_and(|c| !delimiter(*c)) {
            return Err(ParseError::Invalid(STDERR_MERGE_ONLY));
        }
        return Ok(Redirect::MergeError);
    }
    let append = output && input.next_if_eq(&'>').is_some();
    skip_space(input);
    match input.peek() {
        None => return Err(ParseError::Incomplete("ファイル名が必要です")),
        Some(&c) if delimiter(c) => return Err(ParseError::Invalid("ファイル名が必要です")),
        _ => (),
    }
    let path = word(input, false)?;
    if !path.literal && path.value.starts_with("...$") {
        return Err(ParseError::Invalid("配列展開は引数専用です"));
    }
    if path.value.is_empty() {
        return Err(ParseError::Invalid("ファイル名が空です"));
    }
    Ok(if output {
        Redirect::Output {
            path,
            append,
            stderr,
        }
    } else {
        Redirect::Input(path)
    })
}

/// 行全体が有効な場合のみ実行計画を返す。
pub fn capture(line: &str, function: &dyn Fn(&str) -> bool) -> Result<Pipeline<Word>, String> {
    let plans = parse_with(line, function).map_err(|e| e.to_string())?;
    let [plan] = <[_; 1]>::try_from(plans).map_err(|_| "式には単一のパイプラインが必要です")?;
    if plan.background {
        return Err("式では & の代わりに spawn を使ってください".into());
    }
    Ok(plan)
}

pub fn check(line: &str, captured: bool, function: &dyn Fn(&str) -> bool) -> Result<(), String> {
    if captured {
        capture(line, function).map(drop)
    } else {
        parse_with(line, function)
            .map(drop)
            .map_err(|e| e.to_string())
    }
}

pub fn parse(line: &str) -> Result<Vec<Pipeline<Word>>, ParseError> {
    parse_with(line, &|_| false)
}

pub fn parse_with(
    line: &str,
    function: &dyn Fn(&str) -> bool,
) -> Result<Vec<Pipeline<Word>>, ParseError> {
    use ParseError::{Incomplete, Invalid};
    if line.contains('\0') {
        return Err(Invalid("NUL 文字は使えません"));
    }
    let mut input = line.chars().peekable();
    let mut plans = Vec::new();
    let mut pipeline = Pipeline::default();
    let mut command = Command::<Word>::default();
    loop {
        skip_space(&mut input);
        if unsupported_redirect(input.clone(), false) {
            return Err(Invalid(UNSUPPORTED_REDIRECT));
        }
        match input.peek().copied() {
            Some(';' | '\n' | '\r') => return Err(Invalid("未対応の区切りです")),
            Some('<' | '>' | '1' | '2')
                if matches!(input.peek(), Some('<' | '>')) || input.clone().nth(1) == Some('>') =>
            {
                if command.program.value.is_empty() {
                    return Err(Invalid("コマンド名が必要です"));
                }
                if input.peek() == Some(&'<') {
                    if command.bytes.is_some() {
                        return Err(Invalid("標準入力が競合しています"));
                    }
                    if input.clone().take(3).eq("<<<".chars()) {
                        if !pipeline.commands.is_empty()
                            || command
                                .redirects
                                .iter()
                                .any(|r| matches!(r, Redirect::Input(_)))
                        {
                            return Err(Invalid("標準入力が競合しています"));
                        }
                        input.nth(2);
                        skip_space(&mut input);
                        let token = word(&mut input, false)?;
                        if token.literal
                            || !token.value.starts_with(['$', '@'])
                            || token.value.len() < 2
                            || token.value.starts_with("@file:")
                        {
                            return Err(Invalid("<<< には $r.stdout や @name を指定してください"));
                        }
                        command.bytes = Some(ByteInput::Name(token.value));
                        continue;
                    }
                }
                let stderr = input.peek() == Some(&'2');
                // The descriptor digit is part of the operator.
                input.next_if(char::is_ascii_digit);
                command.redirects.push(redirect(&mut input, stderr)?);
            }
            Some('|' | '&') | None => {
                let op = input.next();
                if command.program.value.is_empty() {
                    if op.is_some() {
                        return Err(Invalid("演算子の前にコマンドが必要です"));
                    }
                    if plans.is_empty() && pipeline.commands.is_empty() {
                        break;
                    }
                    return Err(Incomplete("演算子の後にコマンドが必要です"));
                }
                pipeline.commands.push(std::mem::take(&mut command));
                let gate = match op {
                    Some('|') if input.next_if_eq(&'|').is_some() => Gate::Failure,
                    Some('&') if input.next_if_eq(&'&').is_some() => Gate::Success,
                    Some('|') => continue,
                    _ => {
                        pipeline.background = op.is_some();
                        skip_space(&mut input);
                        if input.peek().is_some() || (pipeline.background && !plans.is_empty()) {
                            return Err(Invalid("& は単一パイプラインの末尾に指定してください"));
                        }
                        plans.push(pipeline);
                        break;
                    }
                };
                plans.push(pipeline);
                pipeline = Pipeline {
                    gate,
                    ..Pipeline::default()
                };
            }
            Some(_) => {
                let atom = !command.program.source.is_empty() && function(&command.program.source);
                let arg = word(&mut input, atom)?;
                if command.program.value.is_empty() {
                    if arg.value.is_empty() {
                        return Err(Invalid("コマンド名が空です"));
                    }
                    if !arg.literal && arg.value.starts_with("...$") {
                        return Err(Invalid("配列展開は引数専用です"));
                    }
                    if arg.is_value() {
                        return Err(Invalid(crate::word::VALUE_AS_COMMAND));
                    }
                    command.program = arg;
                } else {
                    command.args.push(arg);
                }
            }
        }
    }
    Ok(plans)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan(line: &str) -> Result<Vec<Pipeline>, ParseError> {
        Ok(parse(line)?
            .into_iter()
            .map(|p| p.resolve(false, Ok).unwrap())
            .collect())
    }
    #[test]
    fn empty_input_has_no_commands() {
        assert!(plan(" \t  ").unwrap().is_empty());
    }
    #[test]
    fn preserves_quoted_empty_and_escaped_arguments() {
        let plans = plan(r#"echo 'a b' "" pre"犬 猫"post a\ b \| 'a\b' "\n\"""#).unwrap();
        assert_eq!(
            plans[0].commands[0].args,
            ["a b", "", "pre犬 猫post", "a b", "|", "a\\b", "\\n\""]
        );
    }
    #[test]
    fn only_unquoted_operators_separate_commands() {
        let plans = plan(" printf '%s' 'a | b'|wc\t-c && a '>' || b 2>log").unwrap();
        assert_eq!(plans[0].commands.len(), 2);
        assert_eq!(plans[0].commands[0].args, ["%s", "a | b"]);
        assert_eq!(plans[0].commands[1].args, ["-c"]);
        assert_eq!(plans[1].gate, Gate::Success);
        assert_eq!(plans[1].commands[0].args, [">"]);
        assert_eq!(plans[2].gate, Gate::Failure);
        assert_eq!(plans[2].commands[0].redirects.len(), 1);
    }
    #[test]
    fn ordinary_redirects_preserve_the_preceding_word() {
        for (line, ordinary) in [
            ("echo x o>out", "echo x o >out"),
            ("echo x | cat o>>'a b' 2>&1", "echo x | cat o >>'a b' 2>&1"),
            ("echo>out", "echo >out"),
            ("echo foo>>out", "echo foo >>out"),
            (r"echo \o>out", "echo o >out"),
            ("echo >o>out", "echo >o >out"),
        ] {
            assert_eq!(plan(line).unwrap(), plan(ordinary).unwrap(), "{line}");
        }
        let plans = plan(r#"echo 'o>out' "o>>log" o\>file"#).unwrap();
        assert_eq!(plans[0].commands[0].args, ["o>out", "o>>log", "o>file"]);
    }
    #[test]
    fn incomplete_input_never_returns_a_partial_pipeline() {
        for line in ["a | ", "a 'b", "a | b \"", "a \\", "a &&", "a 2>"] {
            assert!(
                matches!(plan(line), Err(ParseError::Incomplete(_))),
                "{line:?}"
            );
        }
    }
    #[test]
    fn rejects_invalid_syntax_before_execution() {
        for line in [
            "| a", "a || | b", "a | | c", "''", "a\0b", "a > | b", "a & b", "a;b",
        ] {
            assert!(
                matches!(plan(line), Err(ParseError::Invalid(_))),
                "{line:?}"
            );
        }
    }
}
