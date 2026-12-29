//! 限定した sh / zsh の構文だけを変換する。入力のコマンドは実行しない。
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

const HEADER: &str = "#!/usr/bin/env rush";
const USAGE: &str = "使い方: rush-migrate [--emit] <FILE|->";
type Check<T> = Result<T, &'static str>;

fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
}

// 引用符を取り除かず、引用された語と裸の語を区別したまま検査する。
fn word(input: &str) -> Check<(&str, &str)> {
    let boundary = [' ', '\t', '|'];
    if input.starts_with(['\'', '"']) {
        let quote = &input[..1];
        let end = input[1..].find(quote).ok_or("引用符が閉じていません")? + 2;
        let (token, rest) = input.split_at(end);
        if !rest.is_empty() && !rest.starts_with(boundary) {
            return Err("引用した語の連結や演算子には対応していません");
        }
        if quote == "\"" && (token.contains(['`', '\\']) || token.contains("$(")) {
            return Err("二重引用符内のコマンド置換やエスケープには対応していません");
        }
        return Ok((token, rest));
    }

    let (token, rest) = input.split_at(input.find(boundary).unwrap_or(input.len()));
    if token.contains('`') || token.contains("$(") {
        return Err("コマンド置換や算術展開には対応していません");
    }
    if token.contains('$') {
        return Err("引用されていない展開は単語分割やファイル名展開を伴います");
    }
    if token.contains(['*', '?', '[', '~']) {
        return Err("ファイル名展開やチルダ展開には対応していません");
    }
    if token.contains(['<', '>', '&', ';']) {
        return Err("リダイレクトや制御演算子には対応していません");
    }
    if token.is_empty()
        || !token
            .chars()
            .all(|c| c.is_alphanumeric() || "_./-+:,@%=".contains(c))
    {
        return Err("未対応の記号、引用の連結、またはエスケープです");
    }
    Ok((token, rest))
}

fn check_program(program: &str) -> Check<()> {
    match program {
        "eval" => Err("eval は実行時にコードを解釈します"),
        "try:" | "pin" | "pin-from" | "pins" | "compare" | "recall" | "unpin" | "image"
        | "path" | "suggest" | "prompt" | "gitprompt" | "highlight" | "reload" | "dirs"
        | "jump" | "session" | "timeline" | "flow" | "table" | "view" => {
            Err("rush のワークスペース用コマンドと名前が衝突します")
        }
        _ if program.starts_with('@') => Err("rush の固定結果の参照と衝突します"),
        "." | "source" => Err("source (.) による動的な読み込みには対応していません"),
        "if" | "then" | "elif" | "else" | "fi" | "for" | "while" | "until" | "do" | "done"
        | "case" | "esac" | "in" | "select" | "function" | "time" | "let" | "fn" | "spawn"
        | "await" | "cancel" | ":" | "alias" | "bg" | "break" | "builtin" | "cd" | "command"
        | "continue" | "declare" | "exec" | "exit" | "export" | "fg" | "getopts" | "hash"
        | "jobs" | "local" | "read" | "readonly" | "return" | "set" | "shift" | "trap" | "type"
        | "typeset" | "ulimit" | "umask" | "unalias" | "unset" | "wait" => {
            Err("未対応の予約語または組み込みコマンドです")
        }
        _ if program.starts_with(['\'', '"']) || program.contains('=') => {
            Err("コマンド名は代入や引用を含まない固定の名前にしてください")
        }
        _ => Ok(()),
    }
}

fn translate_line<'a>(line: &'a str, names: &mut HashSet<&'a str>, zsh: bool) -> Check<String> {
    if line.contains(['\0', '\r']) {
        return Err("NUL または CR は使えません");
    }
    let mut input = line.trim_start_matches([' ', '\t']);
    if input.is_empty() || input.starts_with('#') {
        return Ok(line.to_owned());
    }
    let indent = &line[..line.len() - input.len()];
    let declaration = zsh && input.starts_with("typeset ");
    if declaration {
        input = input[8..].trim_start_matches([' ', '\t']);
    }
    if let Some((name, rhs)) = input.split_once('=').filter(|(name, _)| identifier(name)) {
        if zsh
            && (matches!(
                name,
                "path"
                    | "status"
                    | "argv"
                    | "reply"
                    | "pipestatus"
                    | "signals"
                    | "commands"
                    | "functions"
                    | "options"
                    | "fpath"
                    | "cdpath"
                    | "manpath"
                    | "module_path"
                    | "watch"
                    | "mailpath"
                    | "psvar"
                    | "histchars"
                    | "dirstack"
                    | "userdirs"
                    | "parameters"
                    | "aliases"
                    | "builtins"
            ) || name.chars().any(|c| c.is_ascii_uppercase()))
        {
            return Err("zsh の特殊変数や大文字を含む名前は変換できません");
        }
        if !rhs.starts_with(['\'', '"']) {
            return Err("代入の右辺は引用した文字列リテラルに限ります");
        }
        let (value, rest) = word(rhs)?;
        if !rest.trim_matches([' ', '\t']).is_empty()
            || (value.starts_with('"') && value.contains('$'))
        {
            return Err("代入は展開を含まない文字列 1 個だけの行にしてください");
        }
        if matches!(
            name,
            "PATH" | "IFS" | "HOME" | "PWD" | "OLDPWD" | "CDPATH" | "ENV" | "LANG" | "_"
        ) || name.starts_with("LC_")
        {
            return Err("シェルや実行環境の設定を変える代入には対応していません");
        }
        if !names.insert(name) {
            return Err("再代入には対応していません");
        }
        return Ok(format!("{indent}let {name} = {value}"));
    }

    if declaration {
        return Err("typeset は引用された文字列の単一代入だけに対応しています");
    }
    let mut result = indent.to_owned();
    let mut zsh_redirect = false;
    let mut zsh_pipe = false;
    let mut need_program = true;
    let mut need_path = false;
    while !input.is_empty() {
        // 空白で分かれた完全な演算子のみ。引用の内部や連結した語は分解しない。
        let token = input.split([' ', '\t']).next().unwrap();
        if matches!(
            token,
            "&&" | "||" | ">" | ">>" | "<" | "2>" | "2>>" | "2>&1"
        ) {
            if need_program || need_path || !result.ends_with([' ', '\t']) {
                return Err("リダイレクトや条件演算子の前にコマンドと空白が必要です");
            }
            need_program = matches!(token, "&&" | "||");
            need_path = !need_program && token != "2>&1";
            if zsh {
                if need_program {
                    zsh_pipe = false;
                    zsh_redirect = false;
                } else if zsh_pipe || zsh_redirect {
                    return Err("zsh の MULTIOS と複数転送は変換できません");
                } else {
                    zsh_redirect = true;
                }
            }
            result.push_str(token);
            input = &input[token.len()..];
        } else if let Some(rest) = input.strip_prefix('|') {
            if need_program || need_path || rest.starts_with('|') {
                return Err("パイプの左側が未完成か、|| の前後に空白がありません");
            }
            if zsh && zsh_redirect {
                return Err("zsh の MULTIOS と複数転送は変換できません");
            }
            zsh_pipe = true;
            need_program = true;
            result.push('|');
            input = rest;
        } else {
            let (token, rest) = word(input)?;
            if zsh && token.starts_with('=') {
                return Err("zsh の = コマンド展開には対応していません");
            }
            if need_path && matches!(token, "''" | "\"\"") {
                return Err("リダイレクト先が空です");
            }
            need_path = false;
            if need_program {
                check_program(token)?;
                need_program = false;
                if zsh && token == "print" {
                    let tail = rest
                        .trim_start_matches([' ', '\t'])
                        .strip_prefix("-r -- ")
                        .ok_or("zsh print は print -r -- ARG だけに対応しています")?
                        .trim_start_matches([' ', '\t']);
                    let (_, after) = word(tail)?;
                    let next = after.trim_start_matches([' ', '\t']);
                    if !next.is_empty()
                        && !matches!(
                            next.split([' ', '\t']).next(),
                            Some(">" | ">>" | "2>" | "2>>" | "|" | "&&" | "||")
                        )
                    {
                        return Err("print -r -- の引数は 1 個にしてください");
                    }
                    result.push_str("/usr/bin/printf '%s\\n' ");
                    input = tail;
                    continue;
                }
                if zsh
                    && !token.contains('/')
                    && !matches!(
                        token,
                        "printf"
                            | "cat"
                            | "grep"
                            | "true"
                            | "false"
                            | "wc"
                            | "sort"
                            | "uniq"
                            | "tr"
                            | "head"
                            | "tail"
                            | "touch"
                    )
                {
                    return Err("未対応の zsh コマンドです");
                }
                result.push_str(token);
            } else if token.starts_with('"') && token.contains('$') {
                let reference = &token[1..token.len() - 1];
                let name = reference
                    .strip_prefix("${")
                    .and_then(|s| s.strip_suffix('}'))
                    .or_else(|| reference.strip_prefix('$'))
                    .filter(|s| identifier(s))
                    .ok_or("展開は引数全体が \"$name\" の場合だけに対応しています")?;
                if !names.contains(name) {
                    return Err("このスクリプトで代入されていない変数です");
                }
                result.push('$');
                result.push_str(name);
            } else if token.starts_with('@') {
                // rush の @NAME や @file:NAME と解釈されないようにする。
                result.push_str(&format!("'{token}'"));
            } else {
                result.push_str(token);
            }
            input = rest;
        }
        let next = input.trim_start_matches([' ', '\t']);
        result.push_str(&input[..input.len() - next.len()]);
        input = next;
    }
    if need_path {
        return Err("リダイレクト先が必要です");
    }
    if need_program {
        return Err("パイプまたは条件演算子の右側にコマンドが必要です");
    }
    Ok(result)
}

fn migrate(source: &str) -> Result<String, String> {
    let mut names = HashSet::new();
    let mut output = format!("{HEADER}\n");
    let mut zsh = false;
    for (index, line) in source.split_terminator('\n').enumerate() {
        if index == 0 && line.starts_with("#!") {
            zsh = match line {
                "#!/bin/sh" | "#!/usr/bin/sh" | "#!/usr/bin/env sh" => false,
                "#!/bin/zsh" | "#!/usr/bin/zsh" | "#!/usr/bin/env zsh" => true,
                _ => {
                    return Err(
                        "1: オプションなしの sh / zsh 以外の shebang には対応していません".into(),
                    );
                }
            };
            continue;
        }
        let translated = translate_line(line, &mut names, zsh)
            .map_err(|reason| format!("{}: {reason}", index + 1))?;
        output.push_str(&translated);
        output.push('\n');
    }
    Ok(output)
}

// 先頭の shebang 以外は入出力が 1 行ずつ対応するため、全体を 1 ハンクで示せる。
fn diff(source: &str, output: &str) -> String {
    let start = usize::from(!source.is_empty());
    let mut result = format!(
        "--- input.sh\n+++ output.rush\n@@ -{start},{} +1,{} @@\n",
        source.lines().count(),
        output.lines().count()
    );
    let mut lines = output.split_inclusive('\n');
    if !source.starts_with("#!") {
        result.push('+');
        result.push_str(lines.next().unwrap());
    }
    for (old, new) in source.split_inclusive('\n').zip(lines) {
        if old == new {
            result.push(' ');
            result.push_str(old);
        } else {
            result.push('-');
            result.push_str(old);
            if !old.ends_with('\n') {
                result.push_str("\n\\ No newline at end of file\n");
            }
            result.push('+');
            result.push_str(new);
        }
    }
    result
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1).peekable();
    let emit = args.next_if(|arg| arg == "--emit").is_some();
    let file = args.next().ok_or(USAGE)?;
    if args.next().is_some() || (file != "-" && file.to_string_lossy().starts_with('-')) {
        return Err(USAGE.into());
    }
    let path = Path::new(&file);
    let mut source = String::new();
    if file == "-" {
        io::stdin()
            .read_to_string(&mut source)
            .map_err(|e| e.to_string())?;
    } else {
        source = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let output = migrate(&source).map_err(|e| format!("{}:{e}", path.display()))?;
    let text = if emit { output } else { diff(&source, &output) };
    io::stdout()
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("rush-migrate: {reason}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_quoted_references_change() {
        let source = r#"#!/bin/sh
# eval is just a comment
name='hello world'
empty=""
printf '%s\n' "$name" "$empty" '$name' 'a|b'|cat | cat"#;
        assert_eq!(
            migrate(source).unwrap(),
            r#"#!/usr/bin/env rush
# eval is just a comment
let name = 'hello world'
let empty = ""
printf '%s\n' $name $empty '$name' 'a|b'|cat | cat
"#
        );
    }

    #[test]
    fn diff_accounts_for_added_header_and_final_newline() {
        let source = "echo ok\nname='a b'";
        assert_eq!(
            diff(source, &migrate(source).unwrap()),
            "--- input.sh\n+++ output.rush\n@@ -1,2 +1,3 @@\n+#!/usr/bin/env rush\n echo ok\n-name='a b'\n\\ No newline at end of file\n+let name = 'a b'\n"
        );
    }

    #[test]
    fn rejects_unsafe_shell_constructs_at_their_original_line() {
        for (line, reason) in [
            ("echo ok | eval 'date'", "eval"),
            (". \"$name\"", "source"),
            ("source ./file", "source"),
            ("echo $name", "単語分割"),
            ("echo *.rs", "ファイル名展開"),
            ("echo `date`", "コマンド置換"),
            ("echo $(date)", "コマンド置換"),
            ("echo \"$missing\"", "代入されていない"),
            ("echo \"prefix $name\"", "引数全体"),
            ("echo \"$name\"suffix", "連結"),
            ("echo >file", "リダイレクト"),
            ("if true", "予約語"),
            ("cat |", "パイプ"),
            ("echo 'unterminated", "引用符"),
            ("name='again'", "再代入"),
            ("n='env' cmd", "代入"),
            ("PATH='/tmp'", "実行環境"),
        ] {
            let error = migrate(&format!("#!/bin/sh\nname='a b'\n{line}\n")).unwrap_err();
            assert!(
                error.starts_with("3: ") && error.contains(reason),
                "{line}: {error}"
            );
        }
    }

    #[test]
    fn does_not_accept_ambiguous_syntax_as_literal_text() {
        for source in [
            "#!/bin/sh -e\nfalse",
            "#!/bin/bash",
            "cmd|| next",
            "cmd&&next",
            "cmd ||",
            "cmd && | next",
            "cmd > | next",
            "cmd > > out",
            "cmd 2>&2",
            "cmd > ''",
            "cmd << EOF",
            "cmd >",
            "cmd | > out",
            "cmd && eval 'touch marker'",
            "cmd || prompt reset",
            "cmd;next",
            "cmd | | next",
            "cmd | n='a'",
            "'eval' date",
            "e'v'al date",
            "echo a\\ b",
            "echo \"$(date)\"",
            "echo \"$@\"",
            "echo \"${x:-value}\"",
            "echo a\0b",
            "echo ok\r\n",
            "x=unquoted",
            "x=\"$name\"",
            "x='a' 'b'",
        ] {
            assert!(migrate(source).is_err(), "{source:?}");
        }
    }
}
