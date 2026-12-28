use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
    time::Duration,
};
use tempfile::tempdir;
use wait_timeout::ChildExt;

const MIGRATE: &str = env!("CARGO_BIN_EXE_rush-migrate");
const RUSH: &str = env!("CARGO_BIN_EXE_rush");

fn run(dir: &Path, program: &str, args: &[&str]) -> Output {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if child
        .wait_timeout(Duration::from_secs(5))
        .unwrap()
        .is_none()
    {
        let _ = child.kill();
        child.wait().unwrap();
        panic!("timed out: {program} {args:?}");
    }
    child.wait_with_output().unwrap()
}

// sh に渡すのは下の固定サンプルだけ。変換結果は rush で直接実行する。
fn compare(source: &str) -> Output {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    fs::write(dir.join("input.sh"), source).unwrap();
    let emitted = run(dir, MIGRATE, &["--emit", "input.sh"]);
    assert!(emitted.status.success(), "{emitted:?}");
    assert!(emitted.stderr.is_empty(), "{emitted:?}");
    assert!(emitted.stdout.starts_with(b"#!/usr/bin/env rush\n"));
    fs::write(dir.join("output.rush"), emitted.stdout).unwrap();

    let original = run(dir, "/bin/sh", &["input.sh"]);
    let converted = run(dir, RUSH, &["output.rush"]);
    assert_eq!(converted.stdout, original.stdout, "{source}: {converted:?}");
    assert_eq!(converted.stderr, original.stderr, "{source}");
    assert_eq!(converted.status.code(), original.status.code(), "{source}");
    converted
}

#[test]
fn preserves_each_argument_including_empty_strings_and_literal_metacharacters() {
    // printf は引数ごとに書式を繰り返す。NUL で区切れば空の引数も数えられる。
    let output = compare(
        r#"#!/bin/sh
name='hello world'
empty=''
pattern='* | $name'
printf '%s\000' start "$name" "$empty" "$pattern" '$name' '' end
"#,
    );
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        b"start\0hello world\0\0* | $name\0$name\0\0end\0"
    );
}

#[test]
fn at_arguments_are_literals_not_pinned_data() {
    let out = compare("printf '%s\\n' @file:notes @value\n");
    assert_eq!(out.stdout, b"@file:notes\n@value\n");
}

#[test]
fn matches_pipeline_output_and_last_status() {
    let output = compare("printf '%s\\n' 'a b' | tr a-z A-Z\nprintf x | grep absent\n");
    assert_eq!(output.stdout, b"A B\n");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn matches_external_command_error_and_status() {
    let output = compare("cat missing-file\n");
    assert!(!output.stderr.is_empty());
    assert!(!output.status.success());
}

#[test]
fn review_is_a_diff_and_does_not_execute_or_overwrite_the_input() {
    let dir = tempdir().unwrap();
    let source = "name='hello world'\nmkdir marker\necho \"$name\"\n";
    let path = dir.path().join("input.sh");
    fs::write(&path, source).unwrap();
    let output = run(dir.path(), MIGRATE, &["input.sh"]);
    assert!(output.status.success(), "{output:?}");
    let diff = String::from_utf8(output.stdout).unwrap();
    assert!(diff.starts_with("--- input.sh\n+++ output.rush\n@@ "));
    assert!(diff.contains("-name='hello world'\n+let name = 'hello world'\n"));
    assert!(diff.contains("-echo \"$name\"\n+echo $name\n"));
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    assert!(!dir.path().join("marker").exists());
}

#[test]
fn report_script_matches_files_streams_and_skipped_branches() {
    let source = r#"#!/bin/sh
file='report file'
printf '%s\000' 'two words' '' > "$file"
printf '%s' 'tail' >> "$file"
cat < "$file" | cat && printf '%s\n' 'ok'
cat missing 2> errors || printf '%s\n' 'fallback'
cat missing2 2>> errors
cat missing3 2>&1 | cat
true || touch unexpected
false && touch unexpected
printf '%s' 'literal > && ||' > @notes
printf final | grep absent
"#;
    let original = tempdir().unwrap();
    let converted = tempdir().unwrap();
    let a = original.path();
    let b = converted.path();
    fs::write(a.join("input.sh"), source).unwrap();
    let review = run(a, MIGRATE, &["input.sh"]);
    assert!(review.status.success());
    let diff = String::from_utf8(review.stdout).unwrap();
    assert!(diff.contains("+cat < $file | cat &&"));
    let emitted = run(a, MIGRATE, &["--emit", "input.sh"]);
    assert!(emitted.status.success(), "{emitted:?}");
    assert_eq!(
        fs::read_dir(a).unwrap().count(),
        1,
        "must not run any command"
    );
    fs::write(b.join("output.rush"), emitted.stdout).unwrap();
    let old = run(a, "/bin/sh", &["input.sh"]);
    let new = run(b, RUSH, &["output.rush"]);
    assert_eq!(old.status.code(), Some(1));
    assert_eq!(old.status.code(), new.status.code());
    assert_eq!(old.stdout, new.stdout);
    assert_eq!(old.stderr, new.stderr);
    for path in ["report file", "errors", "@notes"] {
        assert_eq!(
            fs::read(a.join(path)).unwrap(),
            fs::read(b.join(path)).unwrap(),
            "{path}"
        );
    }
    assert_eq!(
        fs::read(b.join("report file")).unwrap(),
        b"two words\0\0tail"
    );
    for dir in [a, b] {
        assert!(!dir.join("unexpected").exists());
    }
}

#[test]
fn braced_arguments_and_zsh_print_match_originals() {
    for (exe, source) in [
        (
            "/bin/sh",
            r#"#!/bin/sh
name='two words'
empty=''
/usr/bin/printf '<%s>\000' "${name}" "${empty}" > result
cat result
/usr/bin/printf 'warning\n' 2>&1
false
"#,
        ),
        (
            "/bin/zsh",
            r#"#!/bin/zsh
typeset name='two words'
typeset empty=''
print -r -- "${name}" > result
print -r -- 'literal\t@pin' >> result
print -r -- "${empty}" >> result
/usr/bin/printf '<%s>\000' "${name}" "${empty}"
cat result
false
"#,
        ),
    ] {
        if exe == "/bin/zsh" && !Path::new(exe).exists() {
            eprintln!("no /bin/zsh: differential zsh check requires macOS or zsh");
            continue;
        }
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        fs::write(a.path().join("source"), source).unwrap();
        let emitted = run(a.path(), MIGRATE, &["--emit", "source"]);
        assert!(emitted.status.success(), "{emitted:?}");
        assert!(!a.path().join("result").exists());
        fs::write(b.path().join("converted"), emitted.stdout).unwrap();
        let original = run(
            a.path(),
            exe,
            if exe == "/bin/zsh" {
                &["-f", "source"]
            } else {
                &["source"]
            },
        );
        let converted = run(b.path(), RUSH, &["converted"]);
        assert_eq!(original.status.code(), Some(1));
        assert_eq!(original.status.code(), converted.status.code());
        assert_eq!(original.stdout, converted.stdout, "{exe}");
        assert_eq!(original.stderr, converted.stderr, "{exe}");
        assert_eq!(
            fs::read(a.path().join("result")).unwrap(),
            fs::read(b.path().join("result")).unwrap()
        );
    }
}

#[test]
fn no_partial_zsh_translation_or_builtin_collision() {
    let dir = tempdir().unwrap();
    for line in [
        "print -r -- a b",
        "print -P %n",
        "typeset path='x'",
        "typeset -a a",
        "cat >a >b",
        "cat >out | cat",
        "print -r -- $(touch bad)",
        "session save file",
        "view one 50",
        "reload",
    ] {
        fs::write(
            dir.path().join("input"),
            format!("#!/bin/zsh\ntouch bad\n{line}\n"),
        )
        .unwrap();
        let output = run(dir.path(), MIGRATE, &["--emit", "input"]);
        assert_eq!(output.status.code(), Some(2), "{line}");
        assert!(
            output.stdout.is_empty() && String::from_utf8_lossy(&output.stderr).contains(":3:")
        );
        assert!(!dir.path().join("bad").exists());
    }
}

#[test]
fn unsupported_input_never_emits_partial_output() {
    let dir = tempdir().unwrap();
    for (line, reason) in [
        ("eval \"$name\"", "eval"),
        ("pin x mkdir marker", "ワークスペース"),
        (". \"$name\"", "source"),
        ("source \"$name\"", "source"),
        ("echo $name", "単語分割"),
        ("echo *.txt", "ファイル名展開"),
        ("true && eval 'touch marker'", "eval"),
        ("cat << EXPR", "リダイレクト"),
        ("echo ok >", "リダイレクト"),
        ("cat ok ||", "条件演算子"),
    ] {
        let source = format!("#!/bin/sh\nname='hello world'\n{line}\n");
        fs::write(dir.path().join("input.sh"), source).unwrap();
        for args in [&["input.sh"][..], &["--emit", "input.sh"]] {
            let output = run(dir.path(), MIGRATE, args);
            assert_eq!(output.status.code(), Some(2), "{line}");
            assert!(output.stdout.is_empty(), "{line}");
            let message = String::from_utf8(output.stderr).unwrap();
            assert!(
                message.contains("input.sh:3:") && message.contains(reason),
                "{message}"
            );
        }
    }
}
