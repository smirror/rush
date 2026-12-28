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
fn unsupported_input_never_emits_partial_output() {
    let dir = tempdir().unwrap();
    for (line, reason) in [
        ("eval \"$name\"", "eval"),
        ("pin x mkdir marker", "ワークスペース"),
        (". \"$name\"", "source"),
        ("source \"$name\"", "source"),
        ("echo $name", "単語分割"),
        ("echo *.txt", "ファイル名展開"),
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
