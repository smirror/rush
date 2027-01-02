//! 行単位の言語。コマンド自体の解析と実行は Host に任せる。
#[path = "expression.rs"]
mod expression;
use expression::{Comparison, Expression, calculation};
use nix::sys::signal::Signal;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum RecordMode {
    Lines,
    Paths0,
    Bytes,
    Bytes0,
    Chunks,
}

pub trait Records {
    fn next(&mut self, mode: RecordMode) -> Result<Option<Vec<u8>>, String>;
    fn finish(self: Box<Self>, cancel: bool) -> (u64, Outcome);
}

pub trait Host {
    fn env_value(&self, name: &str) -> Result<String, String> {
        Err(format!("未定義の環境変数: {name:?}"))
    }
    // Inspect literal stage names without resolving arguments or opening files.
    fn visit_programs(
        &self,
        line: &str,
        _known: &dyn Fn(&str) -> bool,
        visit: &mut dyn FnMut(&str),
    ) {
        visit(word(line).0);
    }
    // Only the host's command grammar can distinguish one foreground
    // pipeline from a command list (including quoted control operators).
    fn single_pipeline(&self, _line: &str, _vars: &Variables) -> bool {
        false
    }
    fn stream(&mut self, _line: &str, _vars: &Variables) -> Result<Box<dyn Records>, String> {
        Err("逐次入力は未対応です".into())
    }
    fn finish_stream(&mut self, _id: u64, _code: i32) {}
    fn run(&mut self, line: &str, language: &mut Language) -> Result<Outcome, String>;
    fn capture(&mut self, line: &str, vars: &Variables, background: bool) -> Result<usize, String>;
    fn wait(&mut self, id: usize, cancel: bool) -> Result<Output, String>;
    fn exiting(&self) -> bool;
    fn set_status(&mut self, _status: &Outcome) {}
}

// A typed snapshot is sent over a private pipe. Byte arrays must not turn
// into millions of individually formatted JSON numbers on each stage.
mod binary {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<u8>, D::Error> {
        let encoded = <&str>::deserialize(input)?;
        STANDARD.decode(encoded).map_err(serde::de::Error::custom)
    }
}

#[derive(Serialize, Deserialize)]
pub struct Output {
    #[serde(with = "binary")]
    pub stdout: Vec<u8>,
    #[serde(with = "binary")]
    pub stderr: Vec<u8>,
    pub status: i32,
    pub stages: Vec<(i32, Option<i32>)>,
    pub duration: Duration,
}

#[derive(Clone, Serialize, Deserialize)]
enum Value {
    Output(Arc<Output>),
    Job(usize),
    Bytes(#[serde(with = "binary")] Vec<u8>),
    Data(Json),
}

impl Value {
    fn field(self, key: &str) -> Result<Self, String> {
        use Value::*;
        Ok(match (self, key) {
            (Output(o), "status") => Data(o.status.into()),
            (Output(o), "statuses") => Data(Json::Array(
                o.stages.iter().map(|(code, _)| Json::from(*code)).collect(),
            )),
            (Output(o), "stages") => Data(Json::Array(
                o.stages
                    .iter()
                    .map(|(code, signal)| serde_json::json!({"status":code,"signal":signal}))
                    .collect(),
            )),
            (Output(o), "duration") => Data((o.duration.as_millis() as u64).into()),
            (Output(o), "stderr") => Bytes(o.stderr.clone()),
            (Output(o), "stdout" | "bytes()") => Bytes(o.stdout.clone()),
            (Output(o), method) => return Bytes(o.stdout.clone()).field(method),
            (Bytes(b), "bytes()") => Bytes(b),
            (Bytes(b), "len()") => Data(b.len().into()),
            (Bytes(b), "json()") => {
                Data(serde_json::from_slice(&b).map_err(|e| format!("JSON 変換エラー: {e}"))?)
            }
            (Bytes(b), "text()" | "lines()" | "paths0()") => {
                let text = String::from_utf8(b).map_err(|e| format!("UTF-8 変換エラー: {e}"))?;
                // Validate the entire list before the first iteration. Never
                // substitute replacement characters into a filesystem name.
                if key == "paths0()" {
                    Data(text.split_terminator('\0').collect::<Vec<_>>().into())
                } else if key == "lines()" {
                    Data(text.lines().collect::<Vec<_>>().into())
                } else {
                    Data(text.into())
                }
            }
            (Data(Json::String(s)), "trim()") => Data(s.trim().into()),
            (Data(Json::Object(mut fields)), name) => Data(
                fields
                    .remove(name)
                    .ok_or_else(|| format!("JSON に {name} がありません"))?,
            ),
            _ => return Err(format!("この値に {key} は使えません")),
        })
    }

    fn fields(mut self, keys: &str) -> Result<Self, String> {
        for key in keys.split('.') {
            self = self.field(key)?;
        }
        Ok(self)
    }

    fn scalar(self) -> Result<Json, String> {
        match self {
            Self::Data(v) if !v.is_array() && !v.is_object() => Ok(v),
            _ => Err("単一の値が必要です。出力には .text() を使ってください".into()),
        }
    }
}

fn scalar_argument(value: Json) -> Result<String, String> {
    match value {
        Json::Null => {
            Err("JSON の null は引数にできません。文字列にするには ++ を使ってください".into())
        }
        Json::String(s) => Ok(s),
        other => Ok(other.to_string()),
    }
}

// A statement returns its status and, for a consumed job, the diagnostic
// belonging to that exact status. A later statement supersedes both. Only
// the try: boundary that actually stops evaluation prints the diagnostic.
#[derive(Default)]
pub struct Outcome {
    pub(crate) code: i32,
    pub(crate) signal: Option<Signal>,
    pub(crate) launch_failed: bool,
    diagnostic: Vec<u8>,
}
impl Outcome {
    pub(crate) fn status(code: i32) -> Self {
        Self::completed(code, None)
    }
    pub(crate) fn completed(code: i32, signal: Option<Signal>) -> Self {
        Self {
            code,
            signal,
            ..Self::default()
        }
    }
    fn report(&self, line: usize) {
        use std::io::Write;
        let mut err = std::io::stderr().lock();
        if !self.diagnostic.is_empty() {
            let _ = err.write_all(&self.diagnostic);
            if !self.diagnostic.ends_with(b"\n") {
                let _ = err.write_all(b"\n");
            }
        }
        let _ = writeln!(err, "rush: {line} 行目: try: 終了コード {}", self.code);
    }
}

type Scope = HashMap<String, Value>;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Variables {
    functions: HashMap<String, Arc<Function>>,
    globals: Scope,
    locals: Vec<Scope>,
}

impl Variables {
    pub fn has_function(&self, name: &str) -> bool {
        self.functions.contains_key(name)
    }

    fn bind<'a>(
        &self,
        f: &Function,
        mut args: impl Iterator<Item = &'a str>,
        host: &impl Host,
    ) -> Result<Scope, String> {
        if self.locals.len() >= LIMIT {
            return Err("呼び出しが深すぎます".into());
        }
        let mut scope = Scope::new();
        for param in &f.params {
            let arg = args.next().ok_or("関数の引数が足りません")?;
            scope.insert(param.clone(), self.atom(arg, host)?);
        }
        if args.next().is_some() {
            return Err("関数の引数が多すぎます".into());
        }
        Ok(scope)
    }

    pub fn bind_stage<'a>(
        &self,
        name: &str,
        args: impl Iterator<Item = &'a str>,
        host: &impl Host,
    ) -> Result<Call, String> {
        let f = self.functions.get(name).ok_or("未定義の関数")?;
        let scope = self.bind(f, args, host)?;
        let mut vars = self.clone();
        vars.locals.push(scope);
        Ok(Call {
            name: name.to_owned(),
            vars,
        })
    }
    /// コマンドの引数一つに対応する。展開結果を再解析しない。
    pub fn expand(&self, name: &str) -> Result<String, String> {
        scalar_argument(self.get(name)?.scalar()?)
    }

    pub fn spread(&self, path: &str) -> Result<Vec<String>, String> {
        let Value::Data(Json::Array(items)) = self.get(path)? else {
            return Err("...$ には配列が必要です".into());
        };
        if items.is_empty() {
            return Err("空配列は展開できません（入力待ち防止）".into());
        }
        items
            .into_iter()
            .map(|v| match v {
                Json::String(s) if s.contains('\0') => Err("引数に NUL は使えません".into()),
                Json::Object(_) | Json::Array(_) => Err("配列要素には単一の値が必要です".into()),
                item => scalar_argument(item),
            })
            .collect()
    }

    pub fn bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        match self.get(path)? {
            Value::Bytes(bytes) => Ok(bytes),
            _ => Err("バイト列を指定してください（例: r.stdout / r.stderr）".into()),
        }
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        let (name, keys) = path.split_once('.').unwrap_or((path, ""));
        let v = self
            .locals
            .iter()
            .rev()
            .find_map(|s| s.get(name))
            .or_else(|| self.globals.get(name))
            .ok_or_else(|| format!("未定義の変数: {name}"))?
            .clone();
        if name == path { Ok(v) } else { v.fields(keys) }
    }

    // 比較と関数の引数ではコマンドを暗黙に起動しない。
    fn atom(&self, s: &str, host: &impl Host) -> Result<Value, String> {
        if let Some(q @ ('\'' | '"')) = s.chars().next() {
            Ok(Value::Data(quoted(s, q)?.into()))
        } else if let Some(name) = s.strip_prefix("$env.") {
            Ok(Value::Data(host.env_value(name)?.into()))
        } else if let Ok(n) = s.parse::<i64>() {
            Ok(Value::Data(n.into()))
        } else {
            self.get(s.strip_prefix('$').unwrap_or(s))
        }
    }
}

fn quoted(s: &str, q: char) -> Result<&str, String> {
    s[1..]
        .strip_suffix(q)
        .filter(|t| !t.contains(q))
        .ok_or_else(|| "引用符で囲んだ文字列が必要です".into())
}

// Match word::delimiter: Unicode whitespace is data, not shell syntax.
const SPACE: [char; 2] = [' ', '\t'];
fn word(s: &str) -> (&str, &str) {
    // Typed atoms treat backslashes literally, even before the closing quote.
    // Command conditions use the pipeline lexer instead (see below).
    let start = match s.chars().next() {
        Some(q @ ('\'' | '"')) => s[1..].find(q).map_or(s.len(), |i| i + 2),
        _ => 0,
    };
    let end = s[start..].find(SPACE).map_or(s.len(), |i| start + i);
    (&s[..end], s[end..].trim_start_matches(SPACE))
}

pub(crate) fn identifier(s: &str) -> Result<&str, String> {
    if s.is_empty()
        || s.as_bytes()[0].is_ascii_digit()
        || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err(format!("不正な名前: {s}"));
    }
    Ok(s)
}

// 引用中の ')' やエスケープされた ')' ではコマンドを終えない。
pub(crate) fn command_expr<'a>(
    expr: &'a str,
    function: &dyn Fn(&str) -> bool,
) -> Result<(&'a str, &'a str), String> {
    let typed_stage = |stage: &str| {
        let name = stage
            .trim_start_matches(SPACE)
            .split([' ', '\t', '|', '&', '<', '>', ')'])
            .next()
            .unwrap_or_default();
        !name.is_empty() && function(name)
    };
    let mut typed = typed_stage(expr);
    let mut redirect = false;
    let mut atom = false;
    let mut quote = None;
    let mut chars = expr.char_indices();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (None, ')') => return Ok((&expr[..i], &expr[i + 1..])),
            // The ampersand in 2>&1 redirects stderr within the same stage.
            (None, '&') if expr[..i].ends_with("2>") && expr[i..].starts_with("&1") => (),
            (None, '|' | '&') => typed = typed_stage(&expr[i + 1..]),
            (None, '\'' | '"') => {
                // Redirect paths still obey ordinary shell quoting.
                atom = typed && expr[..i].ends_with(SPACE) && !redirect;
                quote = Some(c);
            }
            (Some(q), c) if q == c => quote = None,
            (Some('"'), '\\') if atom => (),
            (None | Some('"'), '\\') => {
                chars.next();
            }
            _ => (),
        }
        // Only an unescaped operator can put the next word in path position.
        if quote.is_none() && !SPACE.contains(&c) {
            redirect = matches!(c, '<' | '>');
        }
    }
    Err("コマンドを閉じる ) が必要です".into())
}

// ++ accepts explicit scalar references or literal atoms, never a command.
fn parts(
    mut args: &str,
    mut consume: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    if args.is_empty() {
        return Err("++ には連結する値が必要です".into());
    }
    while !args.is_empty() {
        let (piece, rest) = word(args);
        if !(piece.starts_with(['\'', '"', '$']) || piece.parse::<i64>().is_ok()) {
            return Err("++ には引用文字列・整数・$変数を指定してください".into());
        }
        consume(piece)?;
        args = rest;
    }
    Ok(())
}

fn is_atom(expr: &str, head: &str, args: &str) -> bool {
    expr.starts_with(['\'', '"', '$'])
        || expr.parse::<i64>().is_ok()
        || (args.is_empty()
            && head
                .split_once('.')
                .is_some_and(|(name, _)| identifier(name).is_ok()))
}

/// Return the executable part of a statement without evaluating any values.
/// Keep incomplete parentheses editable and use the evaluator's delimiter
/// rules, including quoted and escaped closing parentheses.
pub(crate) fn editing_command(line: &str) -> Option<(&str, bool)> {
    editing_command_with(line, &|_| false)
}

pub(crate) fn editing_command_with<'a>(
    line: &'a str,
    function: &dyn Fn(&str) -> bool,
) -> Option<(&'a str, bool)> {
    let (head, rest) = word(line.trim_start_matches(SPACE));
    let header = rest.strip_suffix(" {").unwrap_or(rest);
    let expr = match head {
        "let" => {
            let (name, rhs) = rest.split_once('=')?;
            identifier(name.trim_matches(SPACE)).ok()?;
            rhs.trim_start_matches(SPACE)
        }
        "if" => {
            if !matches!(Comparison::parse(header), Ok(None))
                || each_command(header, function, Scan::Preview, &mut |_| Ok(())).is_err()
            {
                return None;
            }
            return Some((header, false));
        }
        "for" => {
            let (name, tail) = word(header);
            identifier(name).ok()?;
            let (keyword, expr) = word(tail);
            if keyword == "in" && word(expr).0 == "stream" && !word(expr).1.is_empty() {
                return Some((word(word(expr).1).1, true));
            }
            if keyword != "in" || !expr.starts_with('(') {
                return None;
            }
            expr
        }
        "try:" => return Some((rest, false)),
        "fn" => return None,
        _ => return Some((line, false)),
    };
    let (head, args) = word(expr);
    match head {
        "spawn" => return Some((args, true)),
        "await" | "cancel" | "++" => return None,
        _ if is_atom(expr, head, args) || calculation(head, args) => return None,
        _ => (),
    }
    let command = if let Some(inner) = expr.strip_prefix('(') {
        command_expr(inner, function).map_or(inner, |(command, _)| command)
    } else {
        expr
    };
    Some((command, true))
}

// Wait/cancel are language operations, not aliases or external stages.
// Parenthesized captures and spawn are deliberately not direct wait sites.
pub(crate) fn editing_job(line: &str) -> Option<&'static str> {
    let (head, rest) = word(line.trim_start_matches(SPACE));
    let op = match head {
        "let" => word(rest.split_once('=')?.1.trim_start_matches(SPACE)).0,
        "if" if !matches!(Comparison::parse(rest), Ok(None)) => return None,
        "try:" | "if" => word(rest).0,
        other => other,
    };
    match op {
        "await" => Some("await: ジョブの終了を待機"),
        "cancel" => Some("cancel: ジョブを中断・回収"),
        _ => None,
    }
}

type Block = Vec<(usize, Statement)>;

#[derive(Serialize, Deserialize)]
struct Function {
    params: Vec<String>,
    body: Block,
}

#[derive(Serialize, Deserialize)]
enum Statement {
    Let(String, String),
    Calculate(String, Expression),
    If(Condition, Block, Block),
    For(String, String, Block),
    Stream(String, RecordMode, String, Block),
    Define(String, Arc<Function>),
    Command(String),
    Try(String),
    Return(u8),
}

const LIMIT: usize = 32;

// Preserve the first trailing separator if it is part of an escaped word.
// Plain commands, try:, capture and block headers must pass the same bytes.
fn trim_command(s: &str) -> &str {
    let s = s.trim_start_matches(SPACE);
    let end = s.trim_end_matches(SPACE);
    if end.len() != s.len() && end.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1 {
        &s[..end.len() + s[end.len()..].chars().next().unwrap().len_utf8()]
    } else {
        end
    }
}

#[derive(Serialize, Deserialize)]
enum Condition {
    Compare(Comparison),
    Command(String),
}

impl Condition {
    fn parse(header: &str) -> Result<Self, String> {
        if header.starts_with('(') {
            return Err(
                "if の先頭にコマンド式は使えません。let で値を保存してから比較してください".into(),
            );
        }
        Ok(match Comparison::parse(header)? {
            Some(test) => Self::Compare(test),
            None => Self::Command(header.into()),
        })
    }
}

// Recognize numeric *syntax* here, not just values the integer evaluator can
// represent. A decimal point, exponent, separator or radix prefix must not
// turn a comparison into a command. Names like 7z and ./1.5 remain commands.
fn looks_numeric(text: &str) -> bool {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if !unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return false;
    }
    let compact;
    let number = if unsigned.contains('_') {
        compact = unsigned.replace('_', "");
        compact.as_str()
    } else {
        unsigned
    };
    let radix = match number.as_bytes() {
        [b'0', b'x' | b'X', ..] => 16,
        [b'0', b'o' | b'O', ..] => 8,
        [b'0', b'b' | b'B', ..] => 2,
        _ => return number.parse::<f64>().is_ok(),
    };
    number.len() > 2 && number[2..].chars().all(|c| c.is_digit(radix))
}

// Do not fall through from a value comparison to command execution. A
// command redirect can touch a file even if the executable does not exist.
// Check every stage: unlike a single expression, `true && $n > 0` is invalid.
fn condition_command<'a>(
    header: &'a str,
    bound: &dyn Fn(&str) -> bool,
    function: &dyn Fn(&str) -> bool,
) -> Result<Cow<'a, str>, String> {
    each_command(header, function, Scan::Condition(bound), &mut |stage| {
        validate_stage(stage, bound)
    })
}

const MISSING_TARGET: &str = "ファイル名が必要です";

// Reject `$cmd arg`, unsupported redirects and missing 1>/1>> targets before
// running any statement. Other syntax errors keep their diagnostics from the
// pipeline parser, which also enforces these rules.
fn validate_programs(line: &str, function: &dyn Fn(&str) -> bool) -> Result<(), String> {
    use crate::word::{STDERR_MERGE_ONLY, UNSUPPORTED_REDIRECT};
    let mut found = false;
    let walked = each_command(line, function, Scan::Command, &mut |stage| {
        let word = crate::word::scan(&mut stage.chars().peekable(), false, crate::word::delimiter)?;
        found |= word.is_value();
        Ok(())
    });
    if found {
        return Err(crate::word::VALUE_AS_COMMAND.into());
    }
    match walked {
        Err(e) if e == UNSUPPORTED_REDIRECT || e == STDERR_MERGE_ONLY || e == MISSING_TARGET => {
            Err(format!("構文エラー: {e}"))
        }
        _ => Ok(()),
    }
}

enum Scan<'a> {
    Command,
    Condition(&'a dyn Fn(&str) -> bool),
    Preview,
}

// Visit the source from each command position. The walk follows
// parser::parse_with, including typed function arguments, so operators inside
// quotes never start a new command.
fn each_command<'a>(
    line: &'a str,
    function: &dyn Fn(&str) -> bool,
    context: Scan<'_>,
    visit: &mut dyn FnMut(&str) -> Result<(), String>,
) -> Result<Cow<'a, str>, String> {
    use crate::word::{delimiter, redirect_prefix, scan, unsupported_redirect};
    let mut command = Cow::Borrowed(line);
    let condition = !matches!(context, Scan::Command);
    let bound: &dyn Fn(&str) -> bool = match context {
        Scan::Condition(bound) => bound,
        _ => &|_| false,
    };
    let mut explicit_program = false;
    let mut prefix = expression::StagePrefix::default();
    let mut offset = 0;
    let mut head = true;
    let mut atom = false;
    while let Some(ch) = line[offset..].chars().next() {
        let rest = &line[offset..];
        if !matches!(context, Scan::Preview) && unsupported_redirect(rest.chars(), condition) {
            return Err(crate::word::UNSUPPORTED_REDIRECT.into());
        }
        if let Some(op) = redirect_prefix(rest, condition) {
            if head {
                return Err("if の比較やコマンドの左側がありません".into());
            }
            if condition && op == ">" {
                return Err(
                    "if の > は比較専用です。出力をファイルに転送するには o> を使ってください"
                        .into(),
                );
            }
            // A valid comparison has already consumed the entire header.
            // Never let an unmatched comparison fall back to file I/O, even
            // for explicit executables or commands in a later pipeline stage.
            if condition && matches!(op, "<" | "2>") {
                return Err("if の条件では < と 2> は転送に使えません。比較は条件全体に書いてください。入力にはパイプ、標準エラーの追記には 2>> を使えます".into());
            }
            // Only a condition header gives `o` special meaning. Lower the
            // operator, not quoted text or path words, to ordinary shell syntax.
            if matches!(context, Scan::Condition(_)) && op.starts_with('o') {
                command.to_mut().replace_range(offset..offset + 1, " ");
            }
            offset += op.len();
            if op == "2>&1" {
                // Do not insert a boundary in an invalid merge such as 2>&1o>out.
                if line[offset..].chars().next().is_some_and(|c| !delimiter(c)) {
                    return Err(crate::word::STDERR_MERGE_ONLY.into());
                }
            } else if op == "2>" && line[offset..].starts_with('&') {
                return Err(crate::word::STDERR_MERGE_ONLY.into());
            } else {
                // A path is one ordinary word, not another redirect prefix.
                let path = line[offset..].trim_start_matches(SPACE);
                if matches!(context, Scan::Preview) && path.is_empty() {
                    break;
                }
                let word = scan(&mut path.chars().peekable(), false, delimiter)?;
                if word.source.is_empty() {
                    if matches!(op, "1>" | "1>>") {
                        return Err(MISSING_TARGET.into());
                    }
                    return Err("転送先が必要です".into());
                }
                let after = path[word.source.len()..].trim_start_matches(SPACE);
                if condition
                    && op == "o>"
                    && !explicit_program
                    && !word.literal
                    && prefix.stdout_conflicts(&word.source, after, bound)
                {
                    return Err("比較とファイル転送を区別できません。比較は $n + o > 0、転送は '+' o> '0' のように書いてください".into());
                }
                offset = line.len() - path.len() + word.source.len();
            }
            continue;
        }
        if delimiter(ch) {
            if matches!(ch, '|' | '&') {
                head = true;
            }
            // Consume `&&` whole so that `&&>` is not mistaken for `&>`.
            offset += ch.len_utf8() + usize::from(rest.starts_with("&&"));
            continue;
        }
        if head {
            visit(rest)?;
        }
        let word = scan(&mut rest.chars().peekable(), atom && !head, delimiter)?;
        if condition {
            if head {
                prefix = expression::StagePrefix::start(rest);
            }
            prefix.word(&word.source, bound)?;
            if head {
                // A name like 7-zip cannot denote a variable, even if a
                // following flag looks numeric. Don't exempt `1+2<0`.
                explicit_program = word.literal
                    || word.source.starts_with('/')
                    || word.source.starts_with("./")
                    || word.source.starts_with("../")
                    || (word.source.starts_with(|c: char| c.is_ascii_digit())
                        && prefix.is_plain_head());
            }
        }
        if head {
            atom = function(&word.source);
            head = false;
        }
        offset += word.source.len();
    }
    Ok(command)
}

// Characters outside quotes and escapes, using the rules of word::scan.
fn unquoted(s: &str) -> impl Iterator<Item = (usize, char)> {
    let mut quote = None;
    let mut chars = s.char_indices();
    std::iter::from_fn(move || {
        while let Some((i, c)) = chars.next() {
            match (quote, c) {
                (None, '\'' | '"') => quote = Some(c),
                (Some(q), c) if q == c => quote = None,
                (None | Some('"'), '\\') => {
                    chars.next();
                }
                (None, _) => return Some((i, c)),
                _ => (),
            }
        }
        None
    })
}

// Calls, indexing and substitutions: len(n), n[0], `cmd`, [[. An explicit
// path such as ./(tool) has a slash first, and quoted brackets are only text.
fn looks_called(s: &str) -> bool {
    if unquoted(s).last().is_some_and(|(_, c)| c == '(') {
        return true;
    }
    s != "["
        && unquoted(s)
            .find(|(_, c)| matches!(c, '/' | '(' | ')' | '[' | ']' | '`'))
            .is_some_and(|(_, c)| c != '/')
}

// Numbers, visible variables, pins and calls. n.x is a field of n, but
// n.d/run.sh is a path.
fn known_value(s: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    let root = match s.split_once('.') {
        Some((root, _)) if !s.contains('/') => root,
        _ => s,
    };
    looks_numeric(s)
        || s.starts_with(['$', '@'])
        || root == "argv"
        || bound(root)
        || looks_called(s)
}

// Expressions were parsed before visiting command stages. Never split a
// program name on arithmetic characters: `1-typo` is one word.
fn validate_stage(text: &str, bound: &dyn Fn(&str) -> bool) -> Result<(), String> {
    let first = crate::word::scan(&mut text.chars().peekable(), false, |ch| {
        crate::word::delimiter(ch) || ch == '='
    })?;
    let (mut head, tail) = text.split_at(first.source.len());
    let next = tail.trim_start_matches(SPACE);
    let mut equality = next.starts_with("==") || next.starts_with("!=");
    if tail.starts_with('=') && head.ends_with('!') {
        // In `n!=0` the scan stopped at '='. The '!' belongs to the operator.
        head = &head[..head.len() - 1];
        equality = true;
    }
    let literal = !unquoted(head).any(|(_, c)| c == '/') && is_atom(head, head, "");
    if head.is_empty()
        || head == "not"
        || head.starts_with(['!', '+', '-', '*', '%', '^'])
        || known_value(head.trim_end_matches('!'), bound)
        || (equality && identifier(head).is_ok())
        || (literal
            && (equality
                || next.starts_with('=')
                || (next.starts_with('<') && !next.starts_with("<<<"))))
    {
        return Err("値をコマンドとして実行できません。比較・計算の演算子の前後に空白を入れてください。同名のコマンドは ./ などのパスで指定してください".into());
    }
    Ok(())
}

// Functions see their callers' locals, even across nested calls and pipeline
// stages. Without running commands, conservatively include every binding that
// can enter a function's dynamic scope. Explicit paths remain unambiguous.
fn collect_bindings<'a>(block: &'a Block, names: &mut HashSet<&'a str>) {
    for (_, stmt) in block {
        match stmt {
            Statement::Let(name, _) | Statement::Calculate(name, _) => {
                names.insert(name);
            }
            Statement::For(name, _, body) | Statement::Stream(name, _, _, body) => {
                names.insert(name);
                collect_bindings(body, names);
            }
            Statement::If(_, yes, no) => {
                collect_bindings(yes, names);
                collect_bindings(no, names);
            }
            Statement::Define(_, f) => {
                names.extend(f.params.iter().map(String::as_str));
                collect_bindings(&f.body, names);
            }
            _ => (),
        }
    }
}

fn validate_expression(expr: &str, function: &dyn Fn(&str) -> bool) -> Result<(), String> {
    let (head, args) = word(expr);
    match head {
        "spawn" => validate_programs(args, function),
        "await" | "cancel" | "++" => Ok(()),
        _ if is_atom(expr, head, args) => Ok(()),
        // Leave a malformed capture to the evaluator.
        _ => capture_parts(expr, function)
            .map_or(Ok(()), |(cmd, _)| validate_programs(cmd, function)),
    }
}

fn validate_conditions(
    block: &Block,
    outer: &dyn Fn(&str) -> bool,
    callers: &HashSet<&str>,
    known: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let mut bindings = HashSet::new();
    // As in check(): a body can call later definitions, a statement cannot.
    let mut definitions = HashMap::new();
    for (line, stmt) in block {
        if let Statement::Define(name, _) = stmt {
            definitions.entry(name.as_str()).or_insert(*line);
        }
    }
    let in_body = |name: &str| definitions.contains_key(name) || known(name);
    for (line, stmt) in block {
        let bound = |key: &str| bindings.contains(key) || outer(key);
        let function = |name: &str| definitions.get(name).is_some_and(|n| n < line) || known(name);
        match stmt {
            Statement::Calculate(name, expr) => {
                expr.validate_names(&bound)
                    .map_err(|e| format!("{line} 行目: {e}"))?;
                bindings.insert(name.as_str());
            }
            Statement::Let(name, expr) => {
                validate_expression(expr, &function).map_err(|e| format!("{line} 行目: {e}"))?;
                bindings.insert(name.as_str());
            }
            Statement::Command(cmd) | Statement::Try(cmd) => {
                validate_programs(cmd, &function).map_err(|e| format!("{line} 行目: {e}"))?;
            }
            Statement::If(test, yes, no) => {
                match test {
                    Condition::Compare(expr) => expr.validate(&bound),
                    Condition::Command(header) => {
                        condition_command(header, &bound, &function).map(|_| ())
                    }
                }
                .map_err(|e| format!("{line} 行目: {e}"))?;
                validate_conditions(yes, &bound, callers, &function)?;
                validate_conditions(no, &bound, callers, &function)?;
            }
            Statement::For(name, _, body) | Statement::Stream(name, _, _, body) => {
                match stmt {
                    Statement::For(_, expr, _) if expr.starts_with('(') => {
                        validate_expression(expr, &function)
                    }
                    Statement::Stream(_, _, cmd, _) => validate_programs(cmd, &function),
                    _ => Ok(()),
                }
                .map_err(|e| format!("{line} 行目: {e}"))?;
                validate_conditions(body, &|key| key == name || bound(key), callers, &function)?;
            }
            Statement::Define(_, f) => validate_conditions(
                &f.body,
                &|key| callers.contains(key) || outer(key),
                callers,
                &in_body,
            )?,
            _ => (),
        }
    }
    Ok(())
}

fn program(
    source: &str,
    offset: usize,
    known: &dyn Fn(&str) -> bool,
    function: &dyn Fn(&str) -> bool,
) -> Result<Block, String> {
    let (body, _) = parse(&mut (offset..).zip(source.lines()), 0, false, false)?;
    let mut callers = HashSet::new();
    if body
        .iter()
        .any(|(_, stmt)| matches!(stmt, Statement::Define(..)))
    {
        collect_bindings(&body, &mut callers);
    }
    validate_conditions(&body, known, &callers, function)?;
    Ok(body)
}

// 実行前にブロック全体を組み立てる。戻り値の bool は `} else {` での終了。
fn parse<'a>(
    lines: &mut impl Iterator<Item = (usize, &'a str)>,
    depth: usize,
    allow_else: bool,
    in_function: bool,
) -> Result<(Block, bool), String> {
    if depth > LIMIT {
        return Err("ブロックの入れ子が深すぎます".into());
    }
    let mut body = Vec::new();
    while let Some((i, raw)) = lines.next() {
        let n = i + 1;
        let line = trim_command(raw);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "}" && depth != 0 {
            return Ok((body, false));
        }
        if line == "} else {" && allow_else {
            return Ok((body, true));
        }
        let error = || format!("{n} 行目: 構文エラー: {line}");
        let checked_name = |name: &str| {
            identifier(name)
                .map(str::to_owned)
                .map_err(|e| format!("{n} 行目: {e}"))
        };
        let (head, rest) = word(line);
        let stmt = match head {
            "return" => {
                if !in_function {
                    return Err(format!("{n} 行目: return は関数内専用です"));
                }
                let status = rest.trim_end_matches(SPACE);
                Statement::Return(if status.is_empty() {
                    0
                } else {
                    status
                        .parse()
                        .map_err(|_| format!("{n} 行目: return の終了コードは 0〜255 です"))?
                })
            }
            "try:" => {
                if rest.is_empty()
                    || matches!(
                        word(rest).0,
                        "let" | "if" | "fn" | "for" | "try:" | "spawn" | "return"
                    )
                {
                    return Err(error());
                }
                Statement::Try(rest.into())
            }
            "let" => {
                let (name, expr) = rest.split_once('=').ok_or_else(error)?;
                if expr.trim_matches(SPACE).is_empty() {
                    return Err(error());
                }
                let name = checked_name(name.trim_matches(SPACE))?;
                let expr = trim_command(expr);
                let (head, args) = word(expr);
                if calculation(head, args) {
                    Statement::Calculate(
                        name,
                        Expression::parse(expr, true).map_err(|e| format!("{n} 行目: {e}"))?,
                    )
                } else {
                    Statement::Let(name, expr.into())
                }
            }
            "if" | "for" | "fn" => {
                let header = rest
                    .strip_suffix(" {")
                    .filter(|h| !h.is_empty())
                    .ok_or_else(error)?;
                let header = trim_command(header);
                let (inner, has_else) =
                    parse(lines, depth + 1, head == "if", in_function || head == "fn")?;
                let (name, args) = word(header);
                match head {
                    "if" => {
                        let other = if has_else {
                            parse(lines, depth + 1, false, in_function)?.0
                        } else {
                            vec![]
                        };
                        let test =
                            Condition::parse(header).map_err(|e| format!("{n} 行目: {e}"))?;
                        Statement::If(test, inner, other)
                    }
                    "for" => {
                        let (keyword, expr) = word(args);
                        if keyword != "in" || expr.is_empty() {
                            return Err(error());
                        }
                        let (source, tail) = word(expr);
                        if source == "stream" && !tail.is_empty() {
                            let (mode, command) = word(tail);
                            let sep = match mode {
                                "lines" => RecordMode::Lines,
                                "paths0" => RecordMode::Paths0,
                                "bytes" => RecordMode::Bytes,
                                "bytes0" => RecordMode::Bytes0,
                                "chunks" => RecordMode::Chunks,
                                _ => return Err(error()),
                            };
                            if command.is_empty() {
                                return Err(error());
                            }
                            Statement::Stream(checked_name(name)?, sep, command.into(), inner)
                        } else {
                            Statement::For(checked_name(name)?, expr.into(), inner)
                        }
                    }
                    _ if depth == 0 => {
                        // A function must be callable both as a statement and as an expression.
                        if matches!(
                            name,
                            "let"
                                | "if"
                                | "else"
                                | "for"
                                | "fn"
                                | "spawn"
                                | "await"
                                | "cancel"
                                | "return"
                        ) {
                            return Err(format!("{n} 行目: 予約語は関数名にできません: {name}"));
                        }
                        let mut params = vec![];
                        for param in args.split(SPACE).filter(|s| !s.is_empty()) {
                            if params.iter().any(|p| p == param) {
                                return Err(error());
                            }
                            params.push(checked_name(param)?);
                        }
                        Statement::Define(
                            checked_name(name)?,
                            Arc::new(Function {
                                params,
                                body: inner,
                            }),
                        )
                    }
                    _ => return Err(error()),
                }
            }
            "else" | "spawn" | "}" | "{" => return Err(error()),
            _ if line.ends_with(" {") => return Err(error()),
            _ => Statement::Command(raw.trim_start_matches(SPACE).into()),
        };
        body.push((n, stmt));
    }
    if depth != 0 {
        return Err("ブロックを閉じる } が必要です".into());
    }
    Ok((body, false))
}

// Both evaluation and static inspection use these exact expression boundaries.
fn capture_parts<'a>(
    expr: &'a str,
    function: &dyn Fn(&str) -> bool,
) -> Result<(&'a str, &'a str), String> {
    let (line, suffix) = if let Some(inner) = expr.strip_prefix('(') {
        command_expr(inner, function)?
    } else {
        (expr, "")
    };
    if line.trim_matches(SPACE).is_empty()
        || (!suffix.is_empty()
            && (!suffix.starts_with('.')
                || suffix[1..]
                    .split('.')
                    .any(|s| s.is_empty() || s.contains(char::is_whitespace))))
    {
        return Err("不正なコマンド式です".into());
    }
    Ok((line, suffix))
}

// Inspect both arms and function bodies. Only function names affect the
// grammar; never fetch argument values, expand words or invoke the host.
type CheckPipeline = fn(&str, bool, &dyn Fn(&str) -> bool) -> Result<(), String>;
pub fn check(
    source: &str,
    offset: usize,
    pipeline: CheckPipeline,
    known: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    fn atom(s: &str) -> Result<(), String> {
        if let Some(q @ ('\'' | '"')) = s.chars().next() {
            quoted(s, q)?;
        } else if s.is_empty() || s.contains(char::is_whitespace) || s == "$" {
            return Err("値が必要です".into());
        }
        Ok(())
    }
    fn expression(
        expr: &str,
        pipeline: CheckPipeline,
        function: &dyn Fn(&str) -> bool,
    ) -> Result<(), String> {
        let (head, args) = word(expr);
        match head {
            "spawn" if args.is_empty() => Err("spawn にコマンドが必要です".into()),
            "spawn" => pipeline(args, true, function),
            "await" | "cancel" => atom(args),
            "++" => parts(args, atom),
            _ if is_atom(expr, head, args) => atom(expr),
            _ => pipeline(capture_parts(expr, function)?.0, true, function),
        }
    }
    // Mirrors Language::command for both an ordinary statement and an if test.
    fn command(
        line: &str,
        pipeline: CheckPipeline,
        function: &dyn Fn(&str) -> bool,
    ) -> Result<(), String> {
        match word(line.trim_end_matches(SPACE)) {
            ("await" | "cancel", args) => atom(args),
            _ => pipeline(line, false, function),
        }
    }
    fn walk(
        block: &Block,
        pipeline: CheckPipeline,
        known: &dyn Fn(&str) -> bool,
    ) -> Result<(), String> {
        // Function bodies run at call time and may refer to a later definition.
        // Ordinary statements see only definitions preceding them in the block.
        let mut definitions = std::collections::HashMap::new();
        for (line, stmt) in block {
            if let Statement::Define(name, _) = stmt {
                definitions.entry(name.as_str()).or_insert(*line);
            }
        }
        let in_body = |name: &str| definitions.contains_key(name) || known(name);
        for (n, stmt) in block {
            let function =
                |name: &str| definitions.get(name).is_some_and(|line| line < n) || known(name);
            let result = match stmt {
                Statement::Command(line) | Statement::Try(line) => {
                    command(line, pipeline, &function)
                }
                Statement::Let(_, expr) => expression(expr, pipeline, &function),
                Statement::Calculate(..) | Statement::If(Condition::Compare(_), _, _) => Ok(()),
                Statement::If(Condition::Command(test), _, _) => {
                    condition_command(test, &|_| false, &function)
                        .and_then(|cmd| command(&cmd, pipeline, &function))
                }
                Statement::Stream(_, _, cmd, _) => pipeline(cmd, true, &function),
                Statement::For(_, expr, _) if expr.starts_with('(') => {
                    expression(expr, pipeline, &function)
                }
                Statement::For(_, expr, _) => atom(expr),
                Statement::Define(..) | Statement::Return(_) => Ok(()),
            };
            result.map_err(|e| format!("{n} 行目: {e}"))?;
            match stmt {
                Statement::If(_, a, b) => {
                    walk(a, pipeline, &function)?;
                    walk(b, pipeline, &function)?;
                }
                Statement::For(_, _, body) | Statement::Stream(_, _, _, body) => {
                    walk(body, pipeline, &function)?
                }
                Statement::Define(_, f) => walk(&f.body, pipeline, &in_body)?,
                _ => (),
            }
        }
        Ok(())
    }
    if let Some(i) = source.lines().position(|s| s.contains('\0')) {
        return Err(format!("{} 行目: NUL 文字は使えません", i + offset + 1));
    }
    let body = program(source, offset, &|_| false, known)?;
    walk(&body, pipeline, known)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Data,
    Result,
    Bytes,
    Job(usize),
}

/// The worker receives typed values and an already parsed block, never
/// interpolated source or a script assembled from argument strings.
#[derive(Serialize, Deserialize)]
pub struct Call {
    name: String,
    vars: Variables,
}

impl Call {
    pub fn invoke(self, host: &mut impl Host) -> Result<(i32, bool), String> {
        let f = self
            .vars
            .functions
            .get(&self.name)
            .cloned()
            .ok_or("未定義の関数")?;
        let mut language = Language {
            vars: self.vars,
            ..Language::default()
        };
        let result = language.execute(&f.body, host)?;
        Ok((result.code, language.failed.is_some()))
    }
}

// Leave operators to the pipeline parser. A quoted atom containing `|`
// is still one ordinary function argument.
fn arguments(mut args: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if args.is_empty() {
            return None;
        }
        let (arg, tail) = word(args);
        args = tail;
        Some(arg)
    })
}

fn composed(args: &str) -> bool {
    arguments(args).any(|arg| {
        let tail = match arg.chars().next() {
            Some(q @ ('\'' | '"')) => arg[1..].split_once(q).map_or(arg, |(_, tail)| tail),
            _ => arg,
        };
        tail.contains(['|', '&', '<', '>'])
    })
}

#[derive(Default)]
pub struct Language {
    pub(crate) vars: Variables,
    pub(crate) failed: Option<i32>,
    returning: bool,
}

impl Language {
    // Only top-level metadata crosses into the line editor, never values.
    pub fn bindings(&self) -> impl Iterator<Item = (&String, Binding)> {
        self.vars.globals.iter().map(|(name, value)| {
            (
                name,
                match value {
                    Value::Output(_) => Binding::Result,
                    Value::Bytes(_) => Binding::Bytes,
                    Value::Job(id) => Binding::Job(*id),
                    Value::Data(_) => Binding::Data,
                },
            )
        })
    }

    pub fn function_names(&self) -> impl Iterator<Item = &String> {
        self.vars.functions.keys()
    }

    pub fn set_argv(&mut self, args: Vec<String>) {
        self.vars
            .globals
            .insert("argv".into(), Value::Data(args.into()));
    }

    // A previous REPL input can leave a function whose command condition is
    // now ambiguous. Check reachable bodies before *any* statement, including
    // redirects on the call itself. Do not block unrelated input or redefinition.
    fn preflight_calls(&self, body: &Block, host: &impl Host) -> Result<(), String> {
        if self.vars.functions.is_empty() {
            return Ok(());
        }
        let mut definitions = HashMap::new();
        let mut names = HashSet::new();
        collect_bindings(body, &mut names);
        let mut seen = HashSet::new();
        let mut reached = Vec::new();
        let mut pending: Vec<_> = body.iter().rev().collect();
        while let Some((_, stmt)) = pending.pop() {
            let lookup = |name: &str| {
                definitions
                    .get_key_value(name)
                    .map(|(&key, &f)| (key, f))
                    .or_else(|| {
                        self.vars
                            .functions
                            .get_key_value(name)
                            .map(|(key, f)| (key.as_str(), f.as_ref()))
                    })
            };
            let known = |name: &str| lookup(name).is_some();
            let line = match stmt {
                Statement::Define(name, f) => {
                    definitions.insert(name.as_str(), f.as_ref());
                    seen.clear(); // an existing wrapper may now call a different function
                    continue;
                }
                Statement::If(test, yes, no) => {
                    pending.extend(yes.iter().chain(no).rev());
                    let Condition::Command(line) = test else {
                        continue;
                    };
                    line.as_str()
                }
                Statement::Stream(_, _, cmd, inner) => {
                    pending.extend(inner.iter().rev());
                    cmd.as_str()
                }
                Statement::For(_, expr, _) | Statement::Let(_, expr) => {
                    if let Statement::For(_, _, inner) = stmt {
                        pending.extend(inner.iter().rev());
                        if !expr.starts_with('(') {
                            continue;
                        }
                    }
                    let (head, args) = word(expr);
                    match head {
                        "spawn" => args,
                        "await" | "cancel" | "++" => continue,
                        _ if is_atom(expr, head, args) => continue,
                        _ => {
                            // A malformed capture cannot call a function. Leave its
                            // diagnostic to the evaluator, with the source line.
                            let Ok((cmd, _)) = capture_parts(expr, &known) else {
                                continue;
                            };
                            cmd
                        }
                    }
                }
                Statement::Command(line) | Statement::Try(line) => line.as_str(),
                Statement::Calculate(..) | Statement::Return(_) => continue,
            };
            let mut enqueue = |name: &str| {
                if let Some((key, f)) = lookup(name)
                    && seen.insert(key)
                {
                    names.extend(f.params.iter().map(String::as_str));
                    collect_bindings(&f.body, &mut names);
                    reached.push(f);
                    pending.extend(f.body.iter().rev());
                }
            };
            let (first, args) = word(line.trim_matches(SPACE));
            if known(first) && !composed(args) {
                enqueue(first);
            } else {
                host.visit_programs(line, &known, &mut enqueue);
            }
        }
        let bound = |key: &str| names.contains(key) || self.vars.globals.contains_key(key);
        let function = |name: &str| definitions.contains_key(name) || self.vars.has_function(name);
        for f in reached {
            validate_conditions(&f.body, &bound, &names, &function)?;
        }
        Ok(())
    }

    pub fn eval(&mut self, source: &str, host: &mut impl Host) -> Result<i32, String> {
        self.failed = None;
        self.returning = false;
        let body = program(
            source,
            0,
            &|name| self.vars.globals.contains_key(name),
            &|name| self.vars.has_function(name),
        )?;
        self.preflight_calls(&body, host)?;
        self.execute(&body, host).map(|result| result.code)
    }

    fn execute(&mut self, body: &Block, host: &mut impl Host) -> Result<Outcome, String> {
        let mut status = Outcome::default();
        for (n, stmt) in body {
            if host.exiting() {
                break;
            }
            status = self
                .statement(stmt, host)
                .map_err(|e| format!("{n} 行目: {e}"))?;
            host.set_status(&status);
            if self.returning {
                break;
            }
            if let Some(code) = self.failed {
                // The inner try already reported its diagnostic. Preserve the
                // origin of the failure as it propagates through outer scopes.
                return Ok(Outcome {
                    code,
                    diagnostic: Vec::new(),
                    ..status
                });
            }
            if matches!(stmt, Statement::Try(_)) && status.code != 0 && !host.exiting() {
                status.report(*n);
                self.failed = Some(status.code);
                return Ok(status);
            }
        }
        Ok(status)
    }

    fn scoped(
        &mut self,
        body: &Block,
        scope: Scope,
        host: &mut impl Host,
    ) -> Result<Outcome, String> {
        if self.vars.locals.len() >= LIMIT {
            return Err("呼び出しが深すぎます".into());
        }
        self.vars.locals.push(scope);
        let result = self.execute(body, host);
        self.vars.locals.pop();
        result
    }

    fn statement(&mut self, stmt: &Statement, host: &mut impl Host) -> Result<Outcome, String> {
        match stmt {
            Statement::Let(name, _) | Statement::Calculate(name, _) => {
                let value = match stmt {
                    Statement::Calculate(_, expr) => Value::Data(expr.evaluate(&self.vars, host)?),
                    Statement::Let(_, expr) => self.expression(expr, host)?,
                    _ => unreachable!(),
                };
                if host.exiting() {
                    return Ok(Outcome::default());
                }
                self.vars
                    .locals
                    .last_mut()
                    .unwrap_or(&mut self.vars.globals)
                    .insert(name.clone(), value);
                Ok(Outcome::default())
            }
            Statement::Define(name, f) => {
                self.vars.functions.insert(name.clone(), f.clone());
                Ok(Outcome::default())
            }
            Statement::Command(line) | Statement::Try(line) => self.command(line, host),
            Statement::Return(code) => {
                self.returning = true;
                Ok(Outcome::status(i32::from(*code)))
            }
            Statement::If(test, yes, no) => {
                let cond = match test {
                    Condition::Compare(expr) => expr.evaluate(&self.vars, host)?,
                    Condition::Command(test) => {
                        // A later REPL input can introduce additional bindings.
                        let line = condition_command(
                            test,
                            &|key| {
                                self.vars.globals.contains_key(key)
                                    || self.vars.locals.iter().any(|scope| scope.contains_key(key))
                            },
                            &|name| self.vars.has_function(name),
                        )?;
                        let status = self.command(&line, host)?;
                        if host.exiting() || self.failed.is_some() {
                            return Ok(status);
                        }
                        status.code == 0
                    }
                };
                self.scoped(if cond { yes } else { no }, Scope::new(), host)
            }
            Statement::Stream(name, mode, cmd, body) => {
                let mut source =
                    self.with_pipeline(host, cmd, |host, line, vars| host.stream(line, vars))?;
                let mut status = Outcome::default();
                let read = (|| -> Result<(), String> {
                    while !host.exiting() && self.failed.is_none() && !self.returning {
                        let Some(item) = source.next(*mode)? else {
                            break;
                        };
                        let value = match mode {
                            RecordMode::Lines | RecordMode::Paths0 => Value::Data(
                                String::from_utf8(item)
                                    .map_err(|e| format!("stream: UTF-8 変換エラー: {e}"))?
                                    .into(),
                            ),
                            _ => Value::Bytes(item),
                        };
                        status = self.scoped(body, Scope::from([(name.clone(), value)]), host)?;
                    }
                    Ok(())
                })();
                let cancel =
                    read.is_err() || host.exiting() || self.failed.is_some() || self.returning;
                let (id, producer) = source.finish(cancel);
                let code = producer.code;
                host.finish_stream(id, code);
                read?;
                if !cancel && code != 0 {
                    self.failed = Some(code);
                    eprintln!("rush: stream: 送信側の終了コード {code}");
                    return Ok(producer);
                }
                Ok(status)
            }
            Statement::For(name, expr, body) => {
                let value = if expr.starts_with('(') {
                    self.expression(expr, host)?
                } else {
                    self.vars.atom(expr, host)?
                };
                let Value::Data(Json::Array(values)) = value else {
                    return Err(
                        "for には .lines()、.paths0()、argv または JSON 配列が必要です".into(),
                    );
                };
                let mut status = Outcome::default();
                for v in values {
                    status =
                        self.scoped(body, Scope::from([(name.clone(), Value::Data(v))]), host)?;
                    if host.exiting() || self.failed.is_some() || self.returning {
                        break;
                    }
                }
                Ok(status)
            }
        }
    }

    fn command(&mut self, line: &str, host: &mut impl Host) -> Result<Outcome, String> {
        let (name, args) = word(line.trim_end_matches(SPACE));
        if matches!(name, "await" | "cancel") {
            let result = self.wait(args, name == "cancel", host)?;
            return Ok(Outcome {
                code: result.status,
                signal: result
                    .stages
                    .last()
                    .and_then(|&(_, sig)| Signal::try_from(sig?).ok()),
                diagnostic: result.stderr,
                launch_failed: false,
            });
        }
        if !self.vars.has_function(name) || composed(args) {
            return host.run(line, self);
        }
        self.invoke(name, arguments(args), host)
    }

    // A gated call has already been tokenized. Bind its original typed atoms
    // exactly once, in the same scope as an ordinary standalone call.
    pub(crate) fn invoke<'a>(
        &mut self,
        name: &str,
        args: impl Iterator<Item = &'a str>,
        host: &mut impl Host,
    ) -> Result<Outcome, String> {
        let f = self
            .vars
            .functions
            .get(name)
            .cloned()
            .ok_or("未定義の関数")?;
        let scope = self.vars.bind(&f, args, host)?;
        let result = self.scoped(&f.body, scope, host);
        self.returning = false;
        result
    }

    // Preserve individual stage statuses for existing one-pipeline wrappers.
    // More general bodies run as one isolated stage instead.
    fn with_pipeline<H: Host, T>(
        &mut self,
        host: &mut H,
        line: &str,
        launch: impl FnOnce(&mut H, &str, &Variables) -> Result<T, String>,
    ) -> Result<T, String> {
        let (name, args) = word(line.trim_matches(SPACE));
        let Some(f) = self.vars.functions.get(name).cloned() else {
            return launch(host, line, &self.vars);
        };
        let [(_, Statement::Command(body))] = f.body.as_slice() else {
            return launch(host, line, &self.vars);
        };
        if composed(args) || !host.single_pipeline(body, &self.vars) {
            return launch(host, line, &self.vars);
        }
        let scope = self.vars.bind(&f, arguments(args), host)?;
        self.vars.locals.push(scope);
        let result = self.with_pipeline(host, body, launch);
        self.vars.locals.pop();
        result
    }

    fn wait(&self, args: &str, cancel: bool, host: &mut impl Host) -> Result<Output, String> {
        let Value::Job(id) = self.vars.atom(args, host)? else {
            return Err("spawn の結果が必要です".into());
        };
        host.wait(id, cancel)
    }

    fn expression(&mut self, expr: &str, host: &mut impl Host) -> Result<Value, String> {
        let (head, args) = word(expr);
        match head {
            "spawn" if args.is_empty() => return Err("spawn にコマンドが必要です".into()),
            "spawn" => {
                return self
                    .with_pipeline(host, args, |host, cmd, vars| host.capture(cmd, vars, true))
                    .map(Value::Job);
            }
            "++" => {
                let mut result = String::new();
                parts(args, |piece| {
                    match self.vars.atom(piece, host)?.scalar()? {
                        Json::String(s) => result.push_str(&s),
                        other => result.push_str(&other.to_string()),
                    }
                    Ok(())
                })?;
                if result.contains('\0') {
                    return Err("引数に NUL は使えません".into());
                }
                return Ok(Value::Data(result.into()));
            }
            "await" | "cancel" => {
                return Ok(Value::Output(Arc::new(self.wait(
                    args,
                    head == "cancel",
                    host,
                )?)));
            }
            _ => (),
        }
        if is_atom(expr, head, args) {
            return self.vars.atom(expr, host);
        }
        let (line, suffix) = capture_parts(expr, &|name| self.vars.has_function(name))?;
        let id =
            self.with_pipeline(host, line, |host, cmd, vars| host.capture(cmd, vars, false))?;
        let out = Value::Output(Arc::new(host.wait(id, false)?));
        match suffix.strip_prefix('.') {
            Some(keys) => out.fields(keys),
            None => Ok(out),
        }
    }
}
