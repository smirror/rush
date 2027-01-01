//! Lex a command word without expanding it. Condition checks and pipeline
//! parsing must agree about escapes and adjacent quoted fragments.
use std::{iter::Peekable, str::Chars};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Word {
    pub(crate) value: String,
    pub source: String,
    pub(crate) literal: bool,
}

// A variable or a pin holds data. Its contents never select a program.
pub(crate) const VALUE_AS_COMMAND: &str = "変数や固定した値はコマンドとして実行できません。コマンド名を直接書いてください（外部コマンドなら env $NAME ARG ... も使えます）";

impl Word {
    pub(crate) fn is_value(&self) -> bool {
        !self.literal && self.value.starts_with(['$', '@'])
    }
}

// Shared by workspace slots and syntax-only checks of @file:NAME.
pub(crate) fn valid_pin_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn delimiter(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '|' | '&' | '>' | '<' | ';' | '\n' | '\r')
}

// Only at a token boundary; in `echo>out` the o belongs to the word.
pub(crate) fn redirect_prefix(s: &str, condition: bool) -> Option<&'static str> {
    // Never split a condition's >= into a redirect and a filename starting
    // with '='. Leave the initial word for scan() and the '>' for diagnosis.
    if condition && (s.starts_with("2>=") || s.starts_with("o>=")) {
        return None;
    }
    [
        "2>&1", "2>>", "2>", "1>>", "1>", "o>>", "o>", ">>", ">", "<<<", "<",
    ]
    .into_iter()
    .find(|op| {
        // In a condition header, `1>` is not a redirect; leave it to the existing comparison checks.
        let allowed = if condition {
            *op != "1>"
        } else {
            !op.starts_with('o')
        };
        allowed && s.starts_with(op)
    })
}

pub(crate) const STDERR_MERGE_ONLY: &str = "標準エラーの複製は 2>&1 のみです";

pub(crate) const UNSUPPORTED_REDIRECT: &str =
    "未対応のリダイレクトです（使えるのは <、<<<、>、>>、1>、1>>、2>、2>>、2>&1 のみ）";

// Call only at a token boundary. A single `>` or `<` in a condition header
// belongs to comparison handling, not to this check.
pub(crate) fn unsupported_redirect(mut s: impl Iterator<Item = char>, condition: bool) -> bool {
    let mut ch = s.next();
    let first = ch.filter(char::is_ascii_digit);
    let mut digits = 0_usize;
    while ch.is_some_and(|c| c.is_ascii_digit()) {
        digits += 1;
        ch = s.next();
    }
    let single = first.filter(|_| digits == 1);
    match ch {
        Some('&') => digits == 0 && s.next() == Some('>'),
        Some(op @ ('>' | '<')) => {
            let mut next = s.next();
            let double = next == Some(op);
            if double {
                next = s.next();
            }
            if condition && !double {
                false
            } else if next == Some('&') {
                // Other `2>&` spellings keep their more precise diagnostic.
                single != Some('2') || op != '>' || double
            } else {
                digits != 0 && (op != '>' || !matches!(single, Some('1' | '2')))
            }
        }
        _ => false,
    }
}

pub(crate) fn scan(
    input: &mut Peekable<Chars<'_>>,
    atom: bool,
    stop: fn(char) -> bool,
) -> Result<Word, &'static str> {
    let mut word = Word::default();
    let mut quote = None;
    while let Some(&ch) = input.peek() {
        if quote.is_none() && stop(ch) {
            break;
        }
        input.next();
        word.source.push(ch);
        match (quote, ch) {
            (None, '\'' | '"') => {
                quote = Some(ch);
                word.literal = true;
            }
            (Some(q), c) if q == c => quote = None,
            // Typed function arguments are bound from `source` by Variables::atom.
            // A backslash inside either quote is data, including the last byte.
            (Some('"'), '\\') if atom => word.value.push(ch),
            (None, '\\') | (Some('"'), '\\') => {
                word.literal = true;
                let next = input.next().ok_or("エスケープする文字が必要です")?;
                word.source.push(next);
                if quote.is_some() && !matches!(next, '"' | '\\') {
                    word.value.push('\\');
                }
                word.value.push(next);
            }
            _ => word.value.push(ch),
        }
    }
    if quote.is_some() {
        return Err("引用符が閉じていません");
    }
    Ok(word)
}
