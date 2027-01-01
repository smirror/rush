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
    ["2>&1", "2>>", "2>", "o>>", "o>", ">>", ">", "<<<", "<"]
        .into_iter()
        .find(|op| s.starts_with(op) && (condition || !op.starts_with('o')))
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
