use std::{fmt, iter::Peekable, str::Chars};

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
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

/// 引用部分と非引用部分が隣接する場合も、空白かパイプまでは一つの引数。
fn parse_word(chars: &mut Peekable<Chars<'_>>) -> Result<String, ParseError> {
    let mut word = String::new();
    let mut quote = None;
    while let Some(&ch) = chars.peek() {
        if quote.is_none() && matches!(ch, ' ' | '\t' | '|') {
            break;
        }
        chars.next();
        match (quote, ch) {
            (None, '\'' | '"') => quote = Some(ch),
            (Some(q), c) if q == c => quote = None,
            (None, '\\') | (Some('"'), '\\') => {
                let next = chars
                    .next()
                    .ok_or(ParseError::Incomplete("エスケープする文字が必要です"))?;
                // 二重引用符内では \" と \\ 以外のバックスラッシュを残す。
                if quote.is_some() && !matches!(next, '"' | '\\') {
                    word.push('\\');
                }
                word.push(next);
            }
            (None, '<' | '>' | '&' | ';' | '\n' | '\r') => {
                return Err(ParseError::Invalid("未対応の演算子です"));
            }
            _ => word.push(ch),
        }
    }
    if quote.is_some() {
        return Err(ParseError::Incomplete("引用符が閉じていません"));
    }
    Ok(word)
}

/// 行全体が有効な場合のみコマンドを返す。空入力は空のリストになる。
pub fn parse_cmd(line: &str) -> Result<Vec<Command>, ParseError> {
    if line.contains('\0') {
        return Err(ParseError::Invalid("NUL 文字は使えません"));
    }
    let mut chars = line.chars().peekable();
    let mut commands = Vec::new();
    let mut current: Option<Command> = None;
    while let Some(&ch) = chars.peek() {
        match ch {
            ' ' | '\t' => {
                chars.next();
            }
            '|' => {
                chars.next();
                let command = current
                    .take()
                    .ok_or(ParseError::Invalid("パイプの左側にコマンドが必要です"))?;
                if !commands.is_empty() {
                    return Err(ParseError::Invalid("パイプは 2 コマンドまでです"));
                }
                commands.push(command);
            }
            _ => {
                let word = parse_word(&mut chars)?;
                if let Some(command) = &mut current {
                    command.args.push(word);
                } else if word.is_empty() {
                    return Err(ParseError::Invalid("コマンド名が空です"));
                } else {
                    current = Some(Command {
                        program: word,
                        args: Vec::new(),
                    });
                }
            }
        }
    }
    if let Some(command) = current {
        commands.push(command);
    } else if !commands.is_empty() {
        return Err(ParseError::Incomplete("パイプの右側にコマンドが必要です"));
    }
    Ok(commands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_has_no_commands() {
        assert!(parse_cmd(" \t  ").unwrap().is_empty());
    }

    #[test]
    fn preserves_quoted_empty_and_escaped_arguments() {
        let commands = parse_cmd(r#"echo 'a b' "" pre"犬 猫"post a\ b \| 'a\b' "\n\"""#).unwrap();
        assert_eq!(commands[0].program, "echo");
        assert_eq!(
            commands[0].args,
            ["a b", "", "pre犬 猫post", "a b", "|", "a\\b", "\\n\""]
        );
    }

    #[test]
    fn only_unquoted_pipes_separate_commands() {
        let commands = parse_cmd(" printf '%s' 'a | b'|wc\t-c ").unwrap();
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].program, "printf");
        assert_eq!(commands[0].args, ["%s", "a | b"]);
        assert_eq!(commands[1].program, "wc");
        assert_eq!(commands[1].args, ["-c"]);
    }

    #[test]
    fn incomplete_input_never_returns_a_partial_pipeline() {
        for line in ["a | ", "a 'b", "a | b \"", "a \\"] {
            assert!(
                matches!(parse_cmd(line), Err(ParseError::Incomplete(_))),
                "{line:?}"
            );
        }
    }

    #[test]
    fn rejects_invalid_or_unsupported_syntax_before_execution() {
        for line in [
            "| a",
            "a || b",
            "a | b | c",
            "''",
            "a\0b",
            "a > b",
            "a && b",
            "a;b",
        ] {
            assert!(
                matches!(parse_cmd(line), Err(ParseError::Invalid(_))),
                "{line:?}"
            );
        }
    }
}
