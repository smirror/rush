use std::{fmt, iter::Peekable, str::Chars};

#[derive(Debug, PartialEq, Eq)]
pub enum Redirect {
    Input(String),
    Output {
        path: String,
        append: bool,
        stderr: bool,
    },
    MergeError,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Gate {
    #[default]
    Always,
    Success,
    Failure,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pipeline {
    pub gate: Gate,
    pub commands: Vec<Command>,
    pub background: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Incomplete(&'static str),
    Invalid(&'static str),
    Expansion(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Incomplete(reason) => write!(f, "入力が未完成です: {reason}"),
            Self::Invalid(reason) => write!(f, "構文エラー: {reason}"),
            Self::Expansion(reason) => f.write_str(reason),
        }
    }
}

type Input<'a> = Peekable<Chars<'a>>;
fn skip_space(input: &mut Input) {
    while input.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
}

fn delimiter(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '|' | '&' | '>' | '<' | ';' | '\n' | '\r')
}

/// 隣接する引用部分も一つの引数。展開結果を構文として再解釈しない。
fn word(
    input: &mut Input,
    expand: &mut impl FnMut(&str) -> Result<String, String>,
) -> Result<String, ParseError> {
    let mut value = String::new();
    let mut quote = None;
    let mut literal = false;
    while let Some(&ch) = input.peek() {
        if quote.is_none() && delimiter(ch) {
            break;
        }
        input.next();
        match (quote, ch) {
            (None, '\'' | '"') => {
                quote = Some(ch);
                literal = true;
            }
            (Some(q), c) if q == c => quote = None,
            (None, '\\') | (Some('"'), '\\') => {
                literal = true;
                let next = input
                    .next()
                    .ok_or(ParseError::Incomplete("エスケープする文字が必要です"))?;
                if quote.is_some() && !matches!(next, '"' | '\\') {
                    value.push('\\');
                }
                value.push(next);
            }
            _ => value.push(ch),
        }
    }
    if quote.is_some() {
        return Err(ParseError::Incomplete("引用符が閉じていません"));
    }
    if literal {
        Ok(value)
    } else {
        expand(&value).map_err(ParseError::Expansion)
    }
}

fn redirect(
    input: &mut Input,
    stderr: bool,
    expand: &mut impl FnMut(&str) -> Result<String, String>,
) -> Result<Redirect, ParseError> {
    if stderr {
        input.next();
    }
    let output = input.next() == Some('>');
    if stderr && input.next_if_eq(&'&').is_some() {
        if input.next() != Some('1') || input.peek().is_some_and(|c| !delimiter(*c)) {
            return Err(ParseError::Invalid("標準エラーの複製は 2>&1 のみです"));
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
    let path = word(input, expand)?;
    if path.is_empty() {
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
pub fn parse(
    line: &str,
    mut expand: impl FnMut(&str) -> Result<String, String>,
) -> Result<Vec<Pipeline>, ParseError> {
    use ParseError::{Incomplete, Invalid};
    if line.contains('\0') {
        return Err(Invalid("NUL 文字は使えません"));
    }
    let mut input = line.chars().peekable();
    let mut plans = Vec::new();
    let mut pipeline = Pipeline::default();
    let mut command = Command::default();
    loop {
        skip_space(&mut input);
        match input.peek().copied() {
            Some(';' | '\n' | '\r') => return Err(Invalid("未対応の区切りです")),
            Some('<' | '>') | Some('2')
                if matches!(input.peek(), Some('<' | '>')) || input.clone().nth(1) == Some('>') =>
            {
                if command.program.is_empty() {
                    return Err(Invalid("コマンド名が必要です"));
                }
                let stderr = input.peek() == Some(&'2');
                command
                    .redirects
                    .push(redirect(&mut input, stderr, &mut expand)?);
            }
            Some('|' | '&') | None => {
                let op = input.next();
                if command.program.is_empty() {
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
                let arg = word(&mut input, &mut expand)?;
                if command.program.is_empty() {
                    if arg.is_empty() {
                        return Err(Invalid("コマンド名が空です"));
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
        parse(line, |w| Ok(w.to_owned()))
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
