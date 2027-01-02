//! Typed expressions have no command fallback once a comparison is found.
//! Keep chains flat: long input must not recurse during parsing, IPC or drop.
use super::{Host, Json, Variables, identifier, word};
use serde::{Deserialize, Serialize};

const SYNTAX: &str = "比較・計算には値と演算子が必要です。演算子の前後に空白を入れ、if での出力転送には o> を使ってください";
const INTEGER: &str = "大小比較と計算には 64 ビット符号付き整数が必要です";

#[derive(Serialize, Deserialize)]
pub(super) struct Expression {
    first: String,
    rest: Vec<(char, String)>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Comparison {
    left: Expression,
    op: String,
    right: Expression,
}

const ARITHMETIC: [char; 5] = ['+', '-', '*', '/', '%'];
const STAGE_OP: [char; 6] = ['+', '-', '*', '/', '%', '^'];

fn arithmetic(token: &str) -> bool {
    token.len() == 1 && token.starts_with(ARITHMETIC)
}

fn is_decimal_significand(text: &str) -> bool {
    if !text.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return false;
    }
    let mut digits = 0;
    let mut dots = 0;
    for b in text.bytes() {
        match b {
            b'0'..=b'9' => digits += 1,
            b'.' if dots == 0 => dots = 1,
            b'_' => (),
            _ => return false,
        }
    }
    digits > 0
}

// Keep the '+'/'-' of a decimal exponent (e.g. 1e-2, 1.5E+2, .25e+3, 1_2e-3_0)
// together with its literal instead of splitting it as an arithmetic operator.
// Hex/octal/binary prefixes like 0x1e-2 and names like probe-2 still split.
fn is_exponent_sign(text: &str, op: usize) -> bool {
    if !matches!(text.as_bytes().get(op), Some(b'+' | b'-')) {
        return false;
    }
    let after = &text[op + 1..];
    if !after.is_empty()
        && !after
            .trim_start_matches('_')
            .starts_with(|c: char| c.is_ascii_digit())
    {
        return false;
    }
    text[..op]
        .trim_start_matches(['(', '[', '~', '!'])
        .trim_end_matches('_')
        .strip_suffix(['e', 'E'])
        .is_some_and(is_decimal_significand)
}

fn looks_incomplete_exponent(text: &str) -> bool {
    text.strip_suffix(['+', '-'])
        .unwrap_or(text)
        .trim_end_matches('_')
        .strip_suffix(['e', 'E'])
        .is_some_and(is_decimal_significand)
}

fn split_once_arithmetic(text: &str) -> Option<(&str, char, &str)> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    for (i, c) in super::unquoted(text) {
        if bracket > 0 {
            match c {
                '[' => bracket += 1,
                ']' => bracket -= 1,
                _ => (),
            }
            continue;
        }
        match c {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => (),
            _ if paren == 0 && STAGE_OP.contains(&c) && !is_exponent_sign(text, i) => {
                return Some((&text[..i], c, &text[i + 1..]));
            }
            _ => (),
        }
    }
    None
}

fn arithmetic_parts(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        loop {
            if text.is_empty() {
                return None;
            }
            let (part, rest) = split_once_arithmetic(text)
                .map(|(part, _, rest)| (part, rest))
                .unwrap_or((text, ""));
            text = rest;
            if !part.is_empty() {
                return Some(part);
            }
        }
    })
}

fn is_operator_prefix(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| {
            matches!(
                b,
                b'(' | b'[' | b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'~' | b'!'
            )
        })
}

fn known_operand(part: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    let bare = part
        .trim_start_matches(['(', '[', '~', '!'])
        .trim_end_matches([')', ']', ',']);
    super::known_value(part, bound)
        || looks_incomplete_exponent(part)
        || (!bare.is_empty()
            && !bare.starts_with('/')
            && (super::known_value(bare, bound) || looks_incomplete_exponent(bare)))
}

fn ends_expression_operand(source: &str) -> bool {
    let last = super::unquoted(source).last().map(|(_, c)| c);
    is_operator_prefix(source)
        || last.is_some_and(|c| STAGE_OP.contains(&c) || matches!(c, '(' | '[' | ',' | '~' | '!'))
}

fn is_long_option(source: &str, bound: &dyn Fn(&str) -> bool, calculated: bool) -> bool {
    if source == "--" {
        return true;
    }
    let Some(option) = source.strip_prefix("--") else {
        return false;
    };
    let (name, eq_starts_value) = match option.split_once('=') {
        Some((k, v)) => (k, !v.starts_with('=')),
        None => (option, true),
    };
    let operand_chain = option == name
        && ((calculated && bound(name))
            || (name.contains('-') && arithmetic_parts(name).all(|s| known_operand(s, bound))));
    eq_starts_value
        && !name.is_empty()
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && !super::looks_called(option)
        && !operand_chain
}

fn strip_trailing_dollar(part: &str) -> &str {
    part.strip_suffix('$')
        .filter(|s| !s.is_empty())
        .unwrap_or(part)
}

fn is_expr_atom(part: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    let bare = part.trim_start_matches(['~', '!']);
    known_operand(part, bound) || identifier(bare.split('.').next().unwrap_or_default()).is_ok()
}

fn is_expr_atoms(text: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    let mut parts = arithmetic_parts(text).peekable();
    parts.peek().is_some() && parts.all(|part| is_expr_atom(strip_trailing_dollar(part), bound))
}

#[derive(Clone, Copy)]
struct ClassCtx {
    anchored: bool,
    ends_dollar: bool,
    quantified: bool,
}

fn is_valid_char_range(a: u8, b: u8, allow_adjacent: bool) -> bool {
    let same = (a.is_ascii_digit() && b.is_ascii_digit())
        || (a.is_ascii_lowercase() && b.is_ascii_lowercase())
        || (a.is_ascii_uppercase() && b.is_ascii_uppercase());
    same && (b >= a + 2 || (b == a + 1 && (allow_adjacent || a == b'0')))
}

fn is_char_class_inner(inner: &str, bound: &dyn Fn(&str) -> bool, ctx: ClassCtx) -> bool {
    if inner.is_empty()
        || inner.contains("..")
        || inner.contains("::")
        || inner.contains("@@")
        || inner.contains("((")
        || inner.contains("))")
        || inner
            .bytes()
            .any(|b| matches!(b, b'`' | b'$' | b' ' | b'\t'))
    {
        return false;
    }
    // As a regex, a class is a set of characters, not a number. Its
    // position, digit count and leading zeroes don't change that. Index
    // ambiguity is retained separately until the redirect is parsed.
    if inner.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if inner.len() == 1 {
        return !bound(inner);
    }
    let (negated, body) = match inner.strip_prefix('^') {
        Some(rest) => (true, rest),
        None => (false, inner),
    };
    if body.is_empty()
        || (!negated && body == "()" && !(ctx.anchored || ctx.ends_dollar || ctx.quantified))
        || (body.starts_with('@')
            && body.len() > 1
            && (body[1..].bytes().any(|b| b.is_ascii_alphanumeric())
                || bound(body[1..].split('.').next().unwrap_or_default())))
    {
        return false;
    }
    // Keep negated classes, but don't reinterpret signed, float, radix or
    // exponent forms, bound variables, or field accesses as character sets.
    let root = body.split('.').next().unwrap_or_default();
    let stripped_unary = body.trim_start_matches(['+', '-', '~', '!']);
    let unary_ident = !stripped_unary.is_empty()
        && stripped_unary
            .split('.')
            .all(|part| identifier(part).is_ok())
        && (stripped_unary.bytes().any(|b| b.is_ascii_alphanumeric())
            || bound(stripped_unary.split('.').next().unwrap_or_default()));
    if !negated
        && (super::looks_numeric(body)
            || looks_incomplete_exponent(body)
            || root == "argv"
            || bound(root)
            || (!stripped_unary.is_empty()
                && stripped_unary != body
                && (stripped_unary.starts_with('@')
                    || super::looks_numeric(stripped_unary)
                    || looks_incomplete_exponent(stripped_unary)
                    || unary_ident))
            || (body.contains('.') && body.split('.').all(|part| identifier(part).is_ok())))
    {
        return false;
    }
    let has_alnum = body.bytes().any(|b| b.is_ascii_alphanumeric());
    if has_alnum && body.bytes().any(|b| matches!(b, b'\'' | b'"')) {
        return false;
    }
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut has_range_or_posix = false;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"[:") {
            let Some(end) = body[i + 2..].find(":]") else {
                return false;
            };
            // The class scanner already checked the POSIX name and terminator.
            has_range_or_posix = true;
            i += 2 + end + 2;
            continue;
        }
        // ']' in first position and '[' as a literal are delimited by
        // regex_class. Do not accept a nested index such as [foo[0].
        if bytes[i] == b'[' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_alphanumeric() {
            return false;
        }
        if matches!(bytes[i], b'(' | b')') {
            if has_alnum
                && (!has_range_or_posix
                    || !(ctx.anchored || ctx.ends_dollar || ctx.quantified)
                    || body[i + 1..].bytes().any(|b| b.is_ascii_alphanumeric()))
            {
                return false;
            }
            i += 1;
            continue;
        }
        if has_alnum
            && matches!(
                bytes[i],
                b':' | b'+'
                    | b'*'
                    | b'/'
                    | b'%'
                    | b'^'
                    | b','
                    | b'='
                    | b'!'
                    | b'<'
                    | b'>'
                    | b'&'
                    | b'|'
                    | b'?'
                    | b'~'
            )
        {
            if !has_range_or_posix || body[i + 1..].bytes().any(|b| b.is_ascii_alphanumeric()) {
                return false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'@' {
            if has_alnum && !has_range_or_posix {
                return false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'-' {
            if i != 0 && i + 1 != bytes.len() {
                return false;
            }
            i += 1;
            continue;
        }
        if i + 2 < bytes.len() && bytes[i + 1] == b'-' {
            let multi_digit = bytes[i].is_ascii_digit()
                && ((i > 0 && bytes[i - 1].is_ascii_digit())
                    || (i + 3 < bytes.len() && bytes[i + 3].is_ascii_digit()));
            if multi_digit
                || !is_valid_char_range(bytes[i], bytes[i + 2], ctx.anchored || ctx.quantified)
            {
                return false;
            }
            has_range_or_posix = true;
            i += 3;
            continue;
        }
        i += 1;
    }
    true
}

// Unlike indexing in an expression, a bracket expression does not nest.
// A leading ']' (also after '^') is data, as is '[' except for POSIX atoms.
// Use this same forward boundary for splitting, groups and atom validation.
fn regex_class(source: &str) -> Option<(&str, &str)> {
    let inner = source.strip_prefix('[')?;
    let body = inner.strip_prefix('^').unwrap_or(inner);
    let mut rest = body.strip_prefix(']').unwrap_or(body);
    loop {
        let i = rest.find(['[', ']'])?;
        rest = &rest[i..];
        if let Some(after) = rest.strip_prefix(']') {
            return Some((&inner[..inner.len() - rest.len()], after));
        }
        if let Some(named) = rest.strip_prefix("[:") {
            let (name, after) = named.split_once(":]")?;
            if !matches!(
                name,
                "alnum"
                    | "alpha"
                    | "blank"
                    | "cntrl"
                    | "digit"
                    | "graph"
                    | "lower"
                    | "print"
                    | "punct"
                    | "space"
                    | "upper"
                    | "xdigit"
            ) {
                return None;
            }
            rest = after;
        } else {
            rest = &rest[1..];
        }
    }
}

enum RegexToken<'a> {
    Char(char),
    Class(&'a str),
    Invalid,
}

// A class is one token whose interior is invisible to both the arithmetic
// splitter and the group matcher. Invalid brackets are not end of input.
fn regex_tokens(text: &str) -> impl Iterator<Item = (usize, RegexToken<'_>)> {
    let mut skip_to = 0;
    super::unquoted(text).filter_map(move |(i, ch)| {
        if i < skip_to {
            return None;
        }
        let token = match ch {
            '[' => match regex_class(&text[i..]) {
                Some((inner, after)) => {
                    skip_to = text.len() - after.len();
                    RegexToken::Class(inner)
                }
                None => RegexToken::Invalid,
            },
            ']' => RegexToken::Invalid,
            _ => RegexToken::Char(ch),
        };
        Some((i, token))
    })
}

fn regex_part(text: &str) -> Option<(&str, Option<char>, &str)> {
    let mut depth = 0usize;
    for (i, token) in regex_tokens(text) {
        match token {
            RegexToken::Invalid => return None,
            RegexToken::Char('(') => depth += 1,
            RegexToken::Char(')') => depth = depth.checked_sub(1)?,
            RegexToken::Char(ch)
                if depth == 0 && STAGE_OP.contains(&ch) && !is_exponent_sign(text, i) =>
            {
                return Some((&text[..i], Some(ch), &text[i + 1..]));
            }
            _ => (),
        }
    }
    (depth == 0).then_some((text, None, ""))
}

fn starts_with_char_class(part: &str, bound: &dyn Fn(&str) -> bool, ctx: ClassCtx) -> bool {
    regex_class(part).is_some_and(|(inner, _)| is_char_class_inner(inner, bound, ctx))
}

fn is_regex_segment(part: &str, bound: &dyn Fn(&str) -> bool, ctx: ClassCtx) -> bool {
    if part == "." || part.starts_with('\\') {
        return true;
    }
    if part.starts_with('(') {
        return part.contains(')');
    }
    if part.starts_with('[') {
        return starts_with_char_class(part, bound, ctx);
    }
    if let Some((head, _)) = part.split_once('[') {
        return !head.is_empty()
            && !known_operand(head, bound)
            && !head.starts_with(['$', '@'])
            && starts_with_char_class(&part[head.len()..], bound, ctx);
    }
    !known_operand(part, bound)
        && !part.starts_with(['$', '@'])
        && part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

fn ends_with_regex_atom(part: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    if part.ends_with(')')
        || part == "."
        || (part.ends_with('.') && {
            let stem = &part[..part.len() - 1];
            !stem.is_empty()
                && !known_operand(stem, bound)
                && !super::looks_numeric(stem)
                && !stem.starts_with(['$', '@'])
        })
    {
        return true;
    }
    let bytes = part.as_bytes();
    if bytes.len() >= 2 && bytes[bytes.len() - 2] == b'\\' {
        return true;
    }
    if bytes.last() != Some(&b']') {
        return false;
    }
    // Called only for parts already checked by validate_regex_part.
    matches!(regex_tokens(part).last(), Some((_, RegexToken::Class(_))))
}

fn validate_regex_part(
    part: &str,
    bound: &dyn Fn(&str) -> bool,
    depth: usize,
    has_quantifier: bool,
    ctx: ClassCtx,
) -> bool {
    let mut tokens = regex_tokens(part);
    while let Some((i, token)) = tokens.next() {
        match token {
            RegexToken::Class(inner) => {
                if !is_char_class_inner(inner, bound, ctx) {
                    return false;
                }
            }
            RegexToken::Char('(') => {
                if depth >= 8 {
                    return false;
                }
                let prefix = &part[..i];
                if !prefix.is_empty() {
                    let root = prefix.split('.').next().unwrap_or_default();
                    if prefix.starts_with(['$', '@']) || root == "argv" || bound(root) {
                        return false;
                    }
                }
                let mut nested = 0usize;
                let end = loop {
                    let Some((j, token)) = tokens.next() else {
                        return false;
                    };
                    match token {
                        RegexToken::Invalid => return false,
                        RegexToken::Char('(') => nested += 1,
                        RegexToken::Char(')') if nested == 0 => break j,
                        RegexToken::Char(')') => nested -= 1,
                        _ => (),
                    }
                };
                let inner = &part[i + 1..end];
                let after = &part[end + 1..];
                let quantified = after.starts_with('{') || (after.is_empty() && has_quantifier);
                let plain_regex_group = (prefix.is_empty()
                    || (ctx.anchored && !prefix.contains('.')))
                    && (quantified || inner.contains('\\'))
                    && !inner.contains(',')
                    && !known_operand(inner, bound)
                    && !super::looks_numeric(inner)
                    && !inner.starts_with(['$', '@']);
                if inner.is_empty()
                    || (!inner.contains('[') && !plain_regex_group)
                    || !is_regex_body(inner, bound, false, true, false, depth + 1)
                {
                    return false;
                }
            }
            RegexToken::Invalid | RegexToken::Char(')') => return false,
            _ => (),
        }
    }
    true
}

fn strip_regex_delim<'a>(
    next: &'a str,
    bound: &dyn Fn(&str) -> bool,
    in_group: bool,
    ctx: ClassCtx,
) -> Option<&'a str> {
    if starts_with_char_class(next, bound, ctx) || next.starts_with('(') {
        return Some(next);
    }
    if next == "%" {
        return Some("");
    }
    let after_bs = next
        .strip_prefix("\\\\")
        .or_else(|| next.strip_prefix('\\'));
    if let Some(after_esc) = after_bs
        && let Some(c) = after_esc.chars().next()
        && matches!(
            c,
            '.' | ':'
                | '-'
                | '/'
                | '_'
                | ','
                | ';'
                | '='
                | '@'
                | '#'
                | '+'
                | '*'
                | '?'
                | '^'
                | '$'
                | '%'
                | '!'
                | '~'
                | 'd'
                | 'w'
                | 's'
                | 'D'
                | 'W'
                | 'S'
        )
    {
        return Some(&after_esc[c.len_utf8()..]);
    }
    let c = next.chars().next()?;
    if matches!(c, ':' | '.' | '_' | ',' | ';' | '=' | '@' | '#') {
        return Some(&next[c.len_utf8()..]);
    }
    if matches!(c, '-' | '/') {
        let after = &next[c.len_utf8()..];
        return (in_group || !after.is_empty()).then_some(after);
    }
    None
}

fn is_anchored_dollar_regex(
    core: &str,
    stripped_quant: bool,
    bound: &dyn Fn(&str) -> bool,
    depth: usize,
) -> bool {
    if super::unquoted(core).any(|(_, c)| matches!(c, '`' | '$')) {
        return false;
    }
    if core == "/" && !stripped_quant {
        return true;
    }
    let mut rest = core;
    let mut leading_slash = false;
    let mut leading_minus = false;
    if let Some(after) = rest.strip_prefix('/') {
        leading_slash = true;
        rest = after;
    } else if let Some(after) = rest.strip_prefix("--").or_else(|| rest.strip_prefix('-')) {
        leading_minus = true;
        rest = after;
    }
    let trailing_slash = !stripped_quant && rest.ends_with('/');
    if trailing_slash {
        rest = &rest[..rest.len() - 1];
    }
    if rest.is_empty() {
        return false;
    }
    let mut parts: Vec<(&str, Option<char>, bool)> = Vec::new();
    let mut repeated_sep = false;
    while !rest.is_empty() {
        let Some((part, op, next)) = regex_part(rest) else {
            return false;
        };
        if part.is_empty() {
            return false;
        }
        let has_quantifier = matches!(op, Some('+' | '*')) || (op.is_none() && stripped_quant);
        let ctx = ClassCtx {
            anchored: true,
            ends_dollar: next.is_empty(),
            quantified: has_quantifier || part.contains('{'),
        };
        if !validate_regex_part(part, bound, depth, has_quantifier, ctx) {
            return false;
        }
        if let Some((prefix, _)) = part.split_once('[')
            && !prefix.is_empty()
            && !prefix.contains('(')
        {
            let root = prefix.split('.').next().unwrap_or_default();
            if prefix.starts_with(['$', '@']) || root == "argv" || bound(root) {
                return false;
            }
        }
        match op {
            None => {
                if stripped_quant
                    && (super::looks_numeric(part)
                        || looks_incomplete_exponent(part)
                        || part.starts_with(['~', '!']))
                {
                    return false;
                }
                parts.push((part, None, false));
                break;
            }
            Some('+' | '*') => {
                let numeric_before_delim = !parts.is_empty()
                    && !next.is_empty()
                    && !next.starts_with(['-', '/'])
                    && strip_regex_delim(next, bound, false, ctx).is_some();
                if (!numeric_before_delim && super::looks_numeric(part))
                    || looks_incomplete_exponent(part)
                    || part.starts_with(['~', '!'])
                {
                    return false;
                }
                if next.is_empty() {
                    parts.push((part, op, false));
                    break;
                }
                if next == "%" {
                    parts.push((part, op, true));
                    break;
                }
                if next.starts_with('-') {
                    let after_delim = next.trim_start_matches('-');
                    if after_delim.is_empty()
                        || (next.starts_with("--")
                            && after_delim.starts_with(|c: char| c.is_ascii_digit()))
                    {
                        return false;
                    }
                    if next.starts_with("--") {
                        repeated_sep = true;
                    }
                    parts.push((part, op, true));
                    rest = after_delim;
                } else if let Some(after_delim) = next.strip_prefix('/') {
                    if after_delim.is_empty() {
                        return false;
                    }
                    parts.push((part, op, true));
                    rest = after_delim;
                } else if let Some(after_at) = next.strip_prefix('@')
                    && ends_with_regex_atom(part, bound)
                    && !after_at.is_empty()
                    && !after_at.starts_with('@')
                    && !super::looks_numeric(after_at)
                    && !looks_incomplete_exponent(after_at)
                {
                    parts.push((part, op, true));
                    rest = after_at;
                } else {
                    parts.push((part, op, false));
                    rest = next;
                }
            }
            Some('-' | '/') => {
                let sep = op.unwrap();
                let trimmed = next.trim_start_matches(sep);
                if trimmed.is_empty() {
                    return false;
                }
                if next.starts_with(sep) {
                    if super::looks_numeric(part) || looks_incomplete_exponent(part) {
                        return false;
                    }
                    repeated_sep = true;
                }
                parts.push((part, op, false));
                rest = trimmed;
            }
            Some(_) => return false,
        }
    }
    if parts.is_empty() {
        return false;
    }
    let is_bound_or_unary = |p: &str| {
        if p.starts_with(['~', '!', '@', '$']) {
            return true;
        }
        let root = p.split('.').next().unwrap_or_default();
        !p.starts_with(['[', '(']) && (root == "argv" || bound(root))
    };
    let is_pure_digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let is_numeric_part = |p: &str| super::looks_numeric(p) || looks_incomplete_exponent(p);
    if (leading_slash || leading_minus || trailing_slash)
        && (parts.iter().all(|(p, _, _)| is_numeric_part(p))
            || (parts.len() == 1 && is_bound_or_unary(parts[0].0)))
    {
        return false;
    }
    if parts.len() == 1 {
        let p = parts[0].0;
        if p.starts_with(['~', '!', '@', '$']) || p.ends_with('@') || p.contains("@@") {
            return false;
        }
        return true;
    }
    if parts
        .iter()
        .any(|(p, _, _)| is_bound_or_unary(p) || p.ends_with('@') || p.contains("@@"))
    {
        return false;
    }
    if parts.iter().all(|(p, _, _)| is_numeric_part(p)) {
        if repeated_sep {
            return false;
        }
        let all_digits = parts.iter().all(|(p, _, _)| is_pure_digits(p));
        let same_sep = parts[..parts.len() - 1]
            .iter()
            .all(|(_, op, _)| *op == parts[0].1 && matches!(op, Some('-' | '/')));
        return all_digits
            && same_sep
            && ((parts.len() >= 3 && parts.iter().any(|(p, _, _)| p.len() >= 2))
                || (parts.len() == 2 && parts.iter().all(|(p, _, _)| p.len() >= 2)));
    }
    for w in parts.windows(3) {
        if matches!(w[0].1, Some('+' | '*'))
            && !w[0].2
            && is_numeric_part(w[1].0)
            && matches!(w[1].1, Some('-' | '/'))
            && is_numeric_part(w[2].0)
        {
            return false;
        }
    }
    true
}

fn is_regex_body(
    body: &str,
    bound: &dyn Fn(&str) -> bool,
    anchored: bool,
    in_group: bool,
    allow_bare_operand: bool,
    depth: usize,
) -> bool {
    if super::unquoted(body).any(|(_, c)| c == '`') {
        return false;
    }
    let (core, ends_dollar, stripped_quant) = if in_group {
        (body, false, false)
    } else if let Some(c) = body.strip_suffix("+$").or_else(|| body.strip_suffix("*$")) {
        (c, true, true)
    } else if let Some(c) = body.strip_suffix('$') {
        (c, true, false)
    } else {
        (body, false, false)
    };
    if core.is_empty() {
        return !in_group;
    }
    if anchored && ends_dollar && !in_group {
        return is_anchored_dollar_regex(core, stripped_quant, bound, depth);
    }
    let mut rest = core;
    let mut first = true;
    let mut after_non_arith_delim = false;
    if (anchored || in_group)
        && let Some(after) = rest.strip_prefix('/')
        && !after.is_empty()
    {
        if anchored && !in_group && is_absolute_path(after, bound) {
            return true;
        }
        if anchored && !in_group && after.ends_with('/') {
            let trimmed = &after[..after.len() - 1];
            if trimmed.is_empty() {
                return false;
            }
            rest = trimmed;
        } else {
            rest = after;
        }
        first = false;
    } else if in_group
        && let Some(after) = rest.strip_prefix('-')
        && !after.is_empty()
    {
        rest = after;
        first = false;
    }
    while !rest.is_empty() {
        let Some((part, op, next)) = regex_part(rest) else {
            return false;
        };
        let has_quantifier = matches!(op, Some('+' | '*')) || (op.is_none() && stripped_quant);
        let ctx = ClassCtx {
            anchored: anchored || in_group,
            ends_dollar: ends_dollar && next.is_empty(),
            quantified: has_quantifier || part.contains('{'),
        };
        if part.is_empty() || !validate_regex_part(part, bound, depth, has_quantifier, ctx) {
            return false;
        }
        if let Some((prefix, _)) = part.split_once('[')
            && !prefix.is_empty()
            && !prefix.contains('(')
            && (anchored || !first)
        {
            let root = prefix.split('.').next().unwrap_or_default();
            if prefix.starts_with(['$', '@']) || root == "argv" || bound(root) {
                return false;
            }
        }
        if !anchored
            && !in_group
            && first
            && part.starts_with('[')
            && !starts_with_char_class(part, bound, ctx)
        {
            return false;
        }
        let delim_alnum = after_non_arith_delim
            && !part.starts_with(['$', '@'])
            && !known_operand(part, bound)
            && !looks_incomplete_exponent(part)
            && part.bytes().any(|b| b.is_ascii_alphabetic() || b == b'_');
        let plain_delim_digits = after_non_arith_delim
            && !part.starts_with(['$', '@'])
            && part.starts_with(|c: char| c.is_ascii_digit())
            && (op.is_none()
                || delim_alnum
                || (ends_dollar
                    && (part.contains(':')
                        || part.contains('[')
                        || (op == Some('-')
                            && !next.is_empty()
                            && next.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))
                        || (matches!(op, Some('+' | '*'))
                            && strip_regex_delim(next, bound, in_group, ctx).is_some()))));
        let digit_delim_prefix = (anchored || in_group)
            && matches!(op, Some('-' | '/'))
            && !next.is_empty()
            && !next.starts_with(['-', '/'])
            && next.contains('[')
            && !part.starts_with(['$', '@'])
            && (part.bytes().all(|b| b.is_ascii_digit())
                || (part.starts_with(|c: char| c.is_ascii_digit()) && part.contains(':')));
        let seg_ok = is_regex_segment(part, bound, ctx) || plain_delim_digits || digit_delim_prefix;
        if !first && !seg_ok {
            return false;
        }
        match op {
            None => {
                if first && !ends_dollar {
                    let bare = part.trim_start_matches(['~', '!']);
                    let root = bare.split('.').next().unwrap_or_default();
                    let is_bare_operand = super::looks_numeric(bare)
                        || looks_incomplete_exponent(bare)
                        || bare.starts_with(['$', '@'])
                        || root == "argv"
                        || bound(root);
                    if bare.is_empty()
                        || ((bare != part || !allow_bare_operand) && is_bare_operand)
                        || (in_group && bare.contains(','))
                    {
                        return false;
                    }
                }
                return true;
            }
            Some('+' | '*') if next.is_empty() => {
                return ends_with_regex_atom(part, bound)
                    || (((anchored && allow_bare_operand) || in_group || !first) && seg_ok);
            }
            Some('+' | '*') => {
                if !seg_ok {
                    return false;
                }
                if let Some(after_delim) = strip_regex_delim(next, bound, in_group, ctx) {
                    after_non_arith_delim =
                        next.starts_with([':', '.', '_', ',', ';', '=', '@', '#', '\\']);
                    rest = after_delim;
                } else if (ends_with_regex_atom(part, bound)
                    || ((ends_dollar || next.contains('[')) && seg_ok))
                    && next.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                {
                    after_non_arith_delim = false;
                    rest = next;
                } else if ends_dollar
                    && (ends_with_regex_atom(part, bound) || (anchored && seg_ok))
                    && next.starts_with(|c: char| c.is_ascii_digit())
                {
                    after_non_arith_delim = true;
                    rest = next;
                } else {
                    return false;
                }
                first = false;
            }
            Some('-') if in_group || !next.is_empty() => {
                let trimmed = next.trim_start_matches('-');
                if !seg_ok || (!in_group && trimmed.is_empty()) {
                    return false;
                }
                after_non_arith_delim = false;
                rest = trimmed;
                first = false;
            }
            Some('/')
                if seg_ok
                    && ((in_group && next.is_empty())
                        || (!next.is_empty()
                            && (anchored
                                || in_group
                                || (starts_with_char_class(part, bound, ctx)
                                    && starts_with_char_class(next, bound, ctx))))) =>
            {
                after_non_arith_delim = false;
                rest = next.strip_prefix('/').unwrap_or(next);
                first = false;
            }
            _ => return false,
        }
    }
    true
}

// A complete pattern can still end with an operator before a bound `o>`.
fn regex_pattern(source: &str, bound: &dyn Fn(&str) -> bool, allow_bare_operand: bool) -> bool {
    let (anchored, body) = match source.strip_prefix('^') {
        Some("") => return false,
        Some(rhs) => (true, rhs),
        None if source.starts_with('[') => (false, source),
        None if source.starts_with('(') && source.contains('[') => (false, source),
        None => return false,
    };
    is_regex_body(body, bound, anchored, false, allow_bare_operand, 0)
}

fn is_absolute_path(rhs: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    if is_operator_prefix(rhs)
        || rhs.ends_with("/$")
        || rhs.ends_with(['+', '-', '*', '%', '^', '(', '[', ',', '~', '!'])
        || super::unquoted(rhs).any(|(_, c)| matches!(c, '(' | ')' | '[' | ']' | '`'))
    {
        return false;
    }
    let trimmed = rhs.trim_end_matches('/');
    if trimmed.is_empty() || !trimmed.contains('/') {
        return false;
    }
    let mut slashes = Vec::new();
    for (i, c) in super::unquoted(rhs) {
        if c == '/' {
            slashes.push(i);
        }
    }
    if slashes.is_empty() {
        return false;
    }
    // A multi-segment `/a/b` path has at least one non-empty path segment
    // that is not purely known operands (e.g. `my-dir`, `file`, `usr`).
    // Pure operand chains like `/n/2`, `/2/3`, `/2/3$`, `/1^2/` stay division.
    let mut start = 0;
    for end in slashes.into_iter().chain(std::iter::once(rhs.len())) {
        let segment = &rhs[start..end];
        start = end + 1;
        let seg = strip_trailing_dollar(segment);
        if seg.is_empty() || known_operand(seg, bound) {
            continue;
        }
        let mut parts = arithmetic_parts(segment).peekable();
        if parts.peek().is_none()
            || !parts.all(|part| known_operand(strip_trailing_dollar(part), bound))
        {
            return true;
        }
    }
    false
}

// A complete comparison is handled by Comparison::parse. A comparison at
// the start of a command stage cannot be executed, even after &&, || or |.
// Follow operand/operator slots, ignoring redirects and never expanding a
// word. An ordinary argument ends the prefix, e.g. `test x != y` or
// `grep -1 'needle' $input`.
#[derive(Default)]
enum StageState {
    #[default]
    Head,
    Operand,
    Pending,
    Operator,
    ShortFlag,
    NumFlag,
    FlagOrValue,
    SlashPath,
    Calculated,
    // A name after a calculation may still introduce `name == value`.
    AfterName,
    Arguments,
}

// Only a whole, unexpanded path reference disambiguates a redirect. A
// file pin denotes a path, not the (possibly numeric) contents of `@pin`.
fn named_stream(target: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    if let Some(pin) = target.strip_prefix("@file:") {
        return crate::word::valid_pin_name(pin);
    }
    let Some(path) = target.strip_prefix('$') else {
        return false;
    };
    let mut parts = path.split('.');
    // Only the variable root is an identifier. JSON object keys, unlike
    // identifiers, can start with digits and contain non-ASCII letters.
    identifier(parts.next().unwrap_or_default()).is_ok()
        && parts.all(|field| {
            if matches!(
                field,
                "bytes()" | "text()" | "trim()" | "json()" | "lines()" | "paths0()" | "len()"
            ) {
                return true;
            }
            // A hyphen within a key must not hide subtraction, e.g. .key-1.
            field.split('-').enumerate().all(|(i, part)| {
                !part.is_empty()
                    && part.chars().all(|c| c == '_' || c.is_alphanumeric())
                    && (i == 0 || !known_operand(part, bound))
            })
        })
}

fn operator_word(source: &str) -> bool {
    matches!(source, "?" | ":" | "and" | "or" | "not" | "mod")
}

fn continues_named_rhs(source: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    if operator_word(source)
        || source.starts_with(['(', '[', '?', ':'])
        || source.starts_with("==")
        || source.starts_with("!=")
    {
        return true;
    }
    // Preserve trailing options and paths just as in an ordinary stage. A
    // bound name after '-' or a number after '/' can still be an operand.
    source.starts_with(STAGE_OP)
        && !is_long_option(source, bound, false)
        && !source
            .strip_prefix('-')
            .is_some_and(|arg| identifier(arg).is_ok() && !known_operand(arg, bound))
        && !source
            .strip_prefix('/')
            .is_some_and(|rhs| is_absolute_path(rhs, bound))
}

#[derive(Default)]
pub(super) struct StagePrefix {
    state: StageState,
    depth: usize,
    trailing_operator: bool,
    named_rhs: bool,
}

impl StagePrefix {
    pub(super) fn start(stage: &str) -> Self {
        // In a binary test, even `/`, `-1` and `+` can be the first string.
        // Only the predicate's operator slot belongs to the command; don't
        // exempt an arbitrary expression with `test` as its first operand.
        let (head, args) = word(stage);
        let state = if matches!(head.rsplit('/').next(), Some("[" | "test"))
            && matches!(word(word(args).1).0, "!=" | "==")
        {
            StageState::Arguments
        } else {
            StageState::Head
        };
        Self {
            state,
            ..Self::default()
        }
    }

    pub(super) fn is_plain_head(&self) -> bool {
        matches!(self.state, StageState::Operator)
    }

    fn update_depth(&mut self, source: &str) {
        for (_, c) in super::unquoted(source) {
            match c {
                '(' | '[' => self.depth += 1,
                ')' | ']' => self.depth = self.depth.saturating_sub(1),
                _ => (),
            }
        }
    }

    // Only the explicit `o>` can overlap a variable followed by `>`.
    // `<` and `2>` never reach redirect disambiguation in a condition.
    pub(super) fn stdout_conflicts(
        &mut self,
        target: &str,
        after: &str,
        bound: &dyn Fn(&str) -> bool,
    ) -> bool {
        let possible = match self.state {
            StageState::FlagOrValue => self.trailing_operator,
            StageState::Operand | StageState::Pending => true,
            _ => false,
        };
        if !possible || !bound("o") {
            return false;
        }
        if matches!(self.state, StageState::FlagOrValue) && named_stream(target, bound) {
            // Defer until the next argument, not just the next token. Other
            // redirects don't terminate a possible `$n + 1` comparison.
            self.named_rhs = true;
            return false;
        }
        Self::comparison_target(target, after, bound)
    }

    // A would-be redirect path is only the *first word* of the right side.
    // `0`, `0+` and `0+1` all start the same comparison. Never require the
    // next operand to be in this word. `file-1`, `1-typo` and `/0` are paths.
    fn comparison_target<'a>(
        mut target: &'a str,
        mut after: &'a str,
        bound: &dyn Fn(&str) -> bool,
    ) -> bool {
        loop {
            if target.starts_with('/') {
                return false;
            }
            if super::unquoted(target)
                .any(|(i, c)| matches!(c, '=' | '!') && target.as_bytes().get(i + 1) == Some(&b'='))
            {
                return true;
            }
            if known_operand(strip_trailing_dollar(target), bound)
                || (is_operator_prefix(target) && target != "~")
            {
                return true;
            }
            let parts: Vec<&str> = arithmetic_parts(target).collect();
            let all_expr_atoms = !parts.is_empty()
                && parts
                    .iter()
                    .all(|part| is_expr_atom(strip_trailing_dollar(part), bound));
            if all_expr_atoms {
                if ends_expression_operand(target)
                    || super::unquoted(target).any(|(_, c)| matches!(c, '+' | '*' | '%' | '^'))
                    || (target.contains(STAGE_OP)
                        && parts
                            .iter()
                            .all(|part| known_operand(strip_trailing_dollar(part), bound)))
                {
                    return true;
                }
                let (next, rest) = word(after);
                if next.starts_with(['(', '['])
                    || next.starts_with("==")
                    || next.starts_with("!=")
                    || (is_operator_prefix(next) && next != "~")
                {
                    return true;
                }
                if !is_long_option(next, bound, false)
                    && let Some(op) = next.chars().next().filter(|c| STAGE_OP.contains(c))
                {
                    let rhs = &next[op.len_utf8()..];
                    if matches!(
                        Self::after_operator(op, rhs, bound, false),
                        StageState::Operand | StageState::Pending | StageState::Calculated
                    ) {
                        return true;
                    }
                    if is_expr_atoms(rhs, bound) {
                        if op == '^' {
                            return true;
                        }
                        if op != '/' || !is_absolute_path(rhs, bound) {
                            target = rhs;
                            after = rest;
                            continue;
                        }
                    }
                }
                if after.starts_with('<') && !after.starts_with("<<<") {
                    let rhs = after[1..].trim_start_matches(super::SPACE);
                    if let Ok(next_word) = crate::word::scan(
                        &mut rhs.chars().peekable(),
                        false,
                        crate::word::delimiter,
                    ) && !next_word.source.is_empty()
                        && !next_word.literal
                    {
                        target = &rhs[..next_word.source.len()];
                        after = rhs[next_word.source.len()..].trim_start_matches(super::SPACE);
                        continue;
                    }
                }
            }
            return false;
        }
    }

    // The operator may touch the head (`probe+1+2`) or begin the next
    // word (`probe +1+2`). Inspect the same sequence in either case, without
    // expanding it or parsing a command argument as an expression. A sign
    // between operators does not end a chain. A trailing operator or group
    // opener leaves the next operand (possibly a redirect prefix) outstanding.
    fn after_operator(
        op: char,
        rhs: &str,
        bound: &dyn Fn(&str) -> bool,
        in_chain: bool,
    ) -> StageState {
        if rhs.is_empty() || is_operator_prefix(strip_trailing_dollar(rhs)) {
            return StageState::Pending;
        }
        if op == '/' && !(in_chain && rhs.ends_with('/')) && is_absolute_path(rhs, bound) {
            return StageState::Operator;
        }
        let trailing = ends_expression_operand(strip_trailing_dollar(rhs));
        if super::looks_called(rhs) {
            return if trailing {
                StageState::Pending
            } else {
                StageState::Calculated
            };
        }
        let mut has_value = in_chain || trailing;
        let mut count = 0usize;
        for part in arithmetic_parts(rhs) {
            if matches!(part, "~" | "!" | "$") {
                continue;
            }
            count += 1;
            let atom = strip_trailing_dollar(part);
            if known_operand(atom, bound) {
                has_value = true;
            } else if !is_expr_atom(atom, bound) {
                return StageState::Operator;
            }
        }
        let has_compound_op = super::unquoted(rhs).any(|(_, c)| matches!(c, '+' | '*' | '%' | '^'));
        if count > 0 && (matches!(op, '+' | '*' | '%') || (count >= 2 && has_compound_op)) {
            has_value = true;
        }
        if !has_value {
            StageState::Operator // a flag or a name, e.g. -n, 1-typo, g++
        } else if trailing {
            StageState::Pending
        } else {
            StageState::Calculated
        }
    }

    pub(super) fn word(
        &mut self,
        source: &str,
        bound: &dyn Fn(&str) -> bool,
    ) -> Result<(), String> {
        if std::mem::take(&mut self.named_rhs) && continues_named_rhs(source, bound) {
            return Err(SYNTAX.into());
        }
        self.trailing_operator = false;
        if matches!(self.state, StageState::Arguments) {
            return Ok(());
        }
        // In `/n==3` only `n` is the operand. Determine that boundary
        // before distinguishing division from a path, ignoring quoted text.
        let equality = super::unquoted(source).find_map(|(i, c)| {
            (matches!(c, '=' | '!') && source.as_bytes().get(i + 1) == Some(&b'=')).then_some(i)
        });
        // Unquoted operator words cannot end a calculation and thereby turn
        // the following comparison into a redirect. Ordinary arguments and
        // quoted operators keep their command meaning.
        if matches!(self.state, StageState::Calculated) {
            if operator_word(source) {
                self.state = StageState::Pending;
                return Ok(());
            }
            if self.depth == 0 && identifier(&source[..equality.unwrap_or(source.len())]).is_ok() {
                if equality.is_some() {
                    return Err(SYNTAX.into());
                }
                self.state = StageState::AfterName;
                return Ok(());
            }
        } else if matches!(self.state, StageState::AfterName) {
            if equality == Some(0) {
                return Err(SYNTAX.into());
            }
            self.state = StageState::Arguments;
            return Ok(());
        }
        // Inside an unclosed `(` or `[` group in an expression, stay in the
        // expression across commas, spaces and nested terms until it closes.
        if self.depth > 0 {
            if equality.is_some() {
                return Err("比較は if の条件全体に 1 つだけ書き、演算子の前後に空白を入れてください。引数として渡す比較記号は引用してください".into());
            }
            self.update_depth(source);
            self.state = if ends_expression_operand(source) {
                StageState::Pending
            } else {
                StageState::Calculated
            };
            return Ok(());
        }
        // After a bare command, unbound short flag or single-word numeric flag
        // (`grep [0-9]`, `grep ^[0-9]`, `grep -1 [0-9]`, `grep -i -1 [0-9]`,
        // `grep -E -1 ^[0-9]`, `grep -E [01]`), a closed single-word regex stays
        // in `FlagOrValue` until an arithmetic
        // operator or `==` confirms an expression.
        let allow_bare_caret_operand =
            matches!(self.state, StageState::Operator | StageState::ShortFlag);
        if matches!(
            self.state,
            StageState::Operator
                | StageState::ShortFlag
                | StageState::NumFlag
                | StageState::FlagOrValue
        ) && regex_pattern(source, bound, allow_bare_caret_operand)
        {
            if equality.is_some() {
                return Err("比較は if の条件全体に 1 つだけ書き、演算子の前後に空白を入れてください。引数として渡す比較記号は引用してください".into());
            }
            self.trailing_operator = source.ends_with(['+', '*']);
            self.state = StageState::FlagOrValue;
            return Ok(());
        }
        if matches!(
            self.state,
            StageState::Operator
                | StageState::Calculated
                | StageState::FlagOrValue
                | StageState::SlashPath
                | StageState::ShortFlag
                | StageState::NumFlag
        ) && source.starts_with(['(', '['])
        {
            if equality.is_some() {
                return Err("比較は if の条件全体に 1 つだけ書き、演算子の前後に空白を入れてください。引数として渡す比較記号は引用してください".into());
            }
            self.update_depth(source);
            self.state = if ends_expression_operand(source) {
                StageState::Pending
            } else {
                StageState::Calculated
            };
            return Ok(());
        }
        if matches!(self.state, StageState::SlashPath) && equality == Some(0) {
            // `probe /tmp != /usr`: a path right after the command name
            // followed by a binary predicate operator.
            self.state = StageState::Arguments;
            return Ok(());
        }
        if matches!(self.state, StageState::Calculated | StageState::NumFlag)
            && source.starts_with([')', ']'])
        {
            let prefix_part = &source[..equality.unwrap_or(source.len())];
            let after_close = prefix_part.trim_start_matches([')', ']']);
            if after_close.is_empty() {
                if equality.is_some() {
                    return Err("比較は if の条件全体に 1 つだけ書き、演算子の前後に空白を入れてください。引数として渡す比較記号は引用してください".into());
                }
                return Ok(());
            }
            if let Some(op) = after_close.chars().next().filter(|c| STAGE_OP.contains(c)) {
                if equality.is_some() {
                    return Err("比較は if の条件全体に 1 つだけ書き、演算子の前後に空白を入れてください。引数として渡す比較記号は引用してください".into());
                }
                let rhs = &after_close[op.len_utf8()..];
                self.update_depth(rhs);
                self.state = Self::after_operator(op, rhs, bound, true);
                return Ok(());
            }
            self.state = StageState::Arguments;
            return Ok(());
        }
        let calculated = matches!(self.state, StageState::Calculated | StageState::NumFlag);
        let leading_slash = source.starts_with('/');
        let prefix_part = &source[..equality.unwrap_or(source.len())];
        let multi_slash_path = leading_slash
            && !(matches!(self.state, StageState::Calculated) && prefix_part.ends_with('/'))
            && is_absolute_path(&prefix_part[1..], bound);
        let single_dir_path =
            leading_slash && prefix_part.ends_with('/') && prefix_part.len() > 2 && {
                let seg = &prefix_part[1..prefix_part.len() - 1];
                identifier(seg).is_ok() && !bound(seg)
            };
        // After a real calculation (`+1`, `+foo`), `-foo` and `/foo` continue
        // subtraction/division (multi-segment paths like `/usr/local/bin` still
        // stay paths via `is_absolute_path`). After a single `-1` numeric flag,
        // `-i`/`-E` remain short flags while `/foo` stays division.
        let in_chain = match self.state {
            StageState::Calculated => true,
            StageState::NumFlag => !source.starts_with('-'),
            StageState::FlagOrValue => !source.starts_with(['-', '/']),
            _ => false,
        };
        let attached = prefix_part
            .chars()
            .next()
            .filter(|c| STAGE_OP.contains(c))
            .map(|op| Self::after_operator(op, &prefix_part[op.len_utf8()..], bound, in_chain));
        let long_option = !(matches!(self.state, StageState::Calculated) && source == "--")
            && is_long_option(source, bound, calculated);
        if matches!(
            self.state,
            StageState::Operator
                | StageState::ShortFlag
                | StageState::NumFlag
                | StageState::FlagOrValue
                | StageState::SlashPath
                | StageState::Calculated
        ) && equality != Some(0)
            && (attached.is_none() || long_option)
        {
            self.state = StageState::Arguments;
            return Ok(());
        }
        if equality.is_some() {
            return Err("比較は if の条件全体に 1 つだけ書き、演算子の前後に空白を入れてください。引数として渡す比較記号は引用してください".into());
        }
        self.state = match self.state {
            StageState::Head => {
                if looks_incomplete_exponent(source) {
                    StageState::Pending
                } else if source
                    .strip_suffix("++")
                    .is_some_and(|name| identifier(name).is_ok() && !bound(name))
                {
                    StageState::Operator
                } else {
                    match split_once_arithmetic(source) {
                        Some((name, op, rhs))
                            if identifier(name).is_ok() || super::looks_numeric(name) =>
                        {
                            let next = Self::after_operator(op, rhs, bound, op == '^');
                            if matches!(
                                next,
                                StageState::Operand | StageState::Pending | StageState::Calculated
                            ) {
                                self.update_depth(rhs);
                            }
                            next
                        }
                        _ => StageState::Operator,
                    }
                }
            }
            StageState::Operand | StageState::Pending => {
                self.update_depth(source);
                if ends_expression_operand(source) {
                    StageState::Pending
                } else {
                    StageState::Calculated
                }
            }
            // Bare `-` after a command name can mean stdin (`cat -`). It
            // can still be an operator before `o>` when `o` is bound.
            StageState::Operator if source == "-" => StageState::Operand,
            StageState::Operator if source.len() == 1 && source.starts_with(STAGE_OP) => {
                StageState::Pending
            }
            // `/tmp`, `/tmp/` or `/usr/bin` right after the command name may start a
            // path comparison (`probe /tmp != /usr`) or a spaced call (`/max (1, 2)+`).
            StageState::Operator
                if (leading_slash && matches!(attached, Some(StageState::Operator)))
                    || multi_slash_path
                    || single_dir_path =>
            {
                StageState::SlashPath
            }
            // A numeric option can precede a regex (`grep -i -1 [0-9]`).
            // Likewise `grep -E -n [0-9]` when `n` is also a binding.
            StageState::Operator | StageState::ShortFlag
                if source
                    .strip_prefix('-')
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) =>
            {
                StageState::NumFlag
            }
            StageState::ShortFlag
                if source
                    .strip_prefix('-')
                    .is_some_and(|arg| arg.len() == 1 && identifier(arg).is_ok() && bound(arg)) =>
            {
                StageState::NumFlag
            }
            // A directory like `/tmp/` after a flag stays a path. A bound
            // name like `/count/` can instead be part of a calculation.
            StageState::NumFlag | StageState::ShortFlag | StageState::FlagOrValue
                if multi_slash_path || single_dir_path =>
            {
                StageState::FlagOrValue
            }
            // A path can still be followed by an operator or a group.
            StageState::Calculated | StageState::SlashPath if multi_slash_path => {
                StageState::FlagOrValue
            }
            // Unbound short flag (`grep -E [[:digit:]]`, `grep -1 -E [[:digit:]]`):
            // does not treat `[` as indexing, while `-max (1+2)+` still enters a call.
            StageState::Operator
            | StageState::NumFlag
            | StageState::ShortFlag
            | StageState::FlagOrValue
            | StageState::SlashPath
                if source.starts_with('-')
                    && source[1..]
                        .split('.')
                        .next()
                        .is_some_and(|arg| identifier(arg).is_ok() && !bound(arg))
                    && matches!(attached, Some(StageState::Operator)) =>
            {
                StageState::ShortFlag
            }
            // In `probe -n` the first argument can be a short option,
            // even when n is bound. Keep that possibility only until the
            // next arithmetic operator or group opener: `probe -n +n`,
            // `probe +max (1+2)+` and `probe +1 /max (1+2)+` are chains, as is
            // `probe +1 -n`. Likewise `/n` on its own can be a path.
            StageState::Operator
            | StageState::NumFlag
            | StageState::ShortFlag
            | StageState::FlagOrValue
            | StageState::SlashPath
                if (source
                    .strip_prefix(['+', '*', '/', '%', '^'])
                    .is_some_and(|arg| {
                        identifier(arg.split('.').next().unwrap_or_default()).is_ok()
                    })
                    && matches!(attached, Some(StageState::Operator)))
                    || (matches!(self.state, StageState::Operator)
                        && source
                            .strip_prefix(['-', '/'])
                            .is_some_and(|arg| identifier(arg).is_ok() && bound(arg))) =>
            {
                StageState::FlagOrValue
            }
            _ => {
                let next = attached.unwrap_or(StageState::Operator);
                if matches!(
                    next,
                    StageState::Operand | StageState::Pending | StageState::Calculated
                ) {
                    self.update_depth(source);
                }
                next
            }
        };
        Ok(())
    }
}

// A bare program can take e.g. `-` or `*` as an ordinary argument. In a
// capture, start a calculation only with a number or explicit value reference.
pub(super) fn calculation(head: &str, args: &str) -> bool {
    (head.starts_with('$') || super::looks_numeric(head)) && arithmetic(word(args).0)
}

fn operand(text: &str, integer: bool) -> Result<String, String> {
    if let Some(q @ ('\'' | '"')) = text.chars().next() {
        if integer {
            return Err(INTEGER.into());
        }
        super::quoted(text, q)?;
    } else if text.parse::<i64>().is_err() {
        let mut path = text.strip_prefix('$').unwrap_or(text).split('.');
        if identifier(path.next().unwrap_or_default()).is_err()
            || path.any(|field| {
                field.is_empty()
                    || field.contains(char::is_whitespace)
                    || field.contains(['<', '>', '|', '&', ';'])
                    || field.contains("==")
                    || field.contains("!=")
            })
        {
            return Err(SYNTAX.into());
        }
    }
    Ok(text.into())
}

impl Expression {
    pub(super) fn parse(source: &str, integer: bool) -> Result<Self, String> {
        let (first, mut tail) = word(source);
        let first = operand(first, integer || !tail.is_empty())?;
        let mut rest = Vec::new();
        while !tail.is_empty() {
            let (op, args) = word(tail);
            if !arithmetic(op) {
                return Err(SYNTAX.into());
            }
            let (arg, next) = word(args);
            rest.push((op.as_bytes()[0] as char, operand(arg, true)?));
            tail = next;
        }
        Ok(Self { first, rest })
    }

    pub(super) fn validate_names(&self, bound: &dyn Fn(&str) -> bool) -> Result<(), String> {
        for arg in std::iter::once(&self.first).chain(self.rest.iter().map(|(_, arg)| arg)) {
            let name = arg.split('.').next().unwrap_or_default();
            if identifier(name).is_ok() && name != "argv" && !bound(name) {
                return Err(format!(
                    "比較・計算で未定義の変数: {name}。if での出力転送には o> を使ってください"
                ));
            }
        }
        Ok(())
    }

    pub(super) fn evaluate(&self, vars: &Variables, host: &impl Host) -> Result<Json, String> {
        let number = |arg: &str| {
            vars.atom(arg, host)?
                .scalar()?
                .as_i64()
                .ok_or_else(|| INTEGER.to_string())
        };
        if self.rest.is_empty() {
            return vars.atom(&self.first, host)?.scalar();
        }
        // Finish each product before adding/subtracting it. Keep subtraction
        // separate so that MIN - MIN does not have to negate MIN first.
        let mut term = number(&self.first)?;
        let mut sum = 0_i64;
        let mut subtract = false;
        let combine = |a: i64, b, sub| {
            if sub {
                a.checked_sub(b)
            } else {
                a.checked_add(b)
            }
        };
        let overflow = "整数の計算結果が範囲外です";
        for (op, arg) in &self.rest {
            let rhs = number(arg)?;
            term = match op {
                '+' | '-' => {
                    sum = combine(sum, term, subtract).ok_or(overflow)?;
                    subtract = *op == '-';
                    Some(rhs)
                }
                '*' => term.checked_mul(rhs),
                '/' | '%' if rhs == 0 => return Err("0 で割ることはできません".into()),
                '/' => term.checked_div(rhs),
                '%' => term.checked_rem(rhs),
                _ => return Err(SYNTAX.into()),
            }
            .ok_or(overflow)?;
        }
        Ok(combine(sum, term, subtract).ok_or(overflow)?.into())
    }
}

impl Comparison {
    // Only the entire header can be a comparison. At an operand boundary
    // `2>` spells the integer 2 followed by `>`; longest-match lexing keeps
    // `2>>` and `2>&1` intact. Never rewrite command arguments or quotes.
    pub(super) fn parse(source: &str) -> Result<Option<Self>, String> {
        let mut operand = source;
        loop {
            let (left, op, right) = if crate::word::redirect_prefix(operand, true) == Some("2>") {
                let end = source.len() - operand.len() + 1;
                (
                    &source[..end],
                    ">",
                    operand[2..].trim_start_matches(super::SPACE),
                )
            } else {
                let (_, tail) = word(operand);
                let (op, right) = word(tail);
                if arithmetic(op) {
                    operand = right;
                    continue;
                }
                (
                    source[..source.len() - tail.len()].trim_end_matches(super::SPACE),
                    op,
                    right,
                )
            };
            let integer = match op {
                "==" | "!=" => false,
                ">" | ">=" | "<" => true,
                "<=" if source.starts_with('$') || word(source).0.parse::<i64>().is_ok() => true,
                _ => return Ok(None),
            };
            let sign = source.len() - source[left.len()..].trim_start_matches(super::SPACE).len();
            let lhs = Expression::parse(left, integer);
            let rhs = Expression::parse(right, integer);
            if !super::unquoted(source).any(|(i, _)| i == sign) {
                // A backslash before a closing double quote is data in a
                // typed string but escapes the quote in a command. Only a
                // *complete* typed comparison may override command quoting.
                // In particular the closing quote of a longer command word
                // must not be consumed as part of an unquoted field name.
                let typed_comparison = left.starts_with('"')
                    && lhs.is_ok()
                    && rhs.is_ok()
                    && (right.starts_with(['\'', '"']) || !right.contains('"'));
                if !typed_comparison {
                    return Ok(None);
                }
            }
            return Ok(Some(Self {
                left: lhs?,
                op: op.into(),
                right: rhs?,
            }));
        }
    }

    pub(super) fn validate(&self, bound: &dyn Fn(&str) -> bool) -> Result<(), String> {
        // Keep existing equality semantics (including late-bound references).
        if !matches!(self.op.as_str(), "==" | "!=")
            || !self.left.rest.is_empty()
            || !self.right.rest.is_empty()
        {
            self.left.validate_names(bound)?;
            self.right.validate_names(bound)?;
        }
        Ok(())
    }

    pub(super) fn evaluate(&self, vars: &Variables, host: &impl Host) -> Result<bool, String> {
        let a = self.left.evaluate(vars, host)?;
        let b = self.right.evaluate(vars, host)?;
        match self.op.as_str() {
            "==" => Ok(a == b),
            "!=" => Ok(a != b),
            op => {
                let (a, b) = (a.as_i64().ok_or(INTEGER)?, b.as_i64().ok_or(INTEGER)?);
                Ok(match op {
                    ">" => a > b,
                    ">=" => a >= b,
                    "<" => a < b,
                    "<=" => a <= b,
                    _ => return Err(SYNTAX.into()),
                })
            }
        }
    }
}
