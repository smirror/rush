use std::{
    fs,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn run(source: &str, value: Option<&str>, check: bool) -> Output {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("test.rush"), source).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rush"));
    cmd.current_dir(dir.path())
        .env("HOME", dir.path())
        .env_remove("RUSH_SAMPLE")
        .stdin(Stdio::null())
        .args(check.then_some("--check"))
        .arg("test.rush");
    if let Some(value) = value {
        cmd.env("RUSH_SAMPLE", value);
    }
    cmd.output().unwrap()
}

#[test]
fn one_string_across_value_and_command_contexts() {
    let source = r#"
let env = 'ordinary'
fn show x {
    printf '<%s>' $x
}
let saved = $env.RUSH_SAMPLE
if $env.RUSH_SAMPLE == '42' {
    printf string
}
if saved == $env.RUSH_SAMPLE {
    printf '<%s>' $env $saved $env.RUSH_SAMPLE
    show $env.RUSH_SAMPLE
    show $env.RUSH_SAMPLE | cat
    let captured = show $env.RUSH_SAMPLE
    let text = captured.text()
    printf '%s' $text
}
"#;
    for value in [
        "",
        "*",
        "a b * $env.OTHER | cat",
        "42",
        "null",
        r#"{"a":1}"#,
    ] {
        let out = run(source, Some(value), false);
        assert!(out.status.success(), "{out:?}");
        let prefix = if value == "42" { "string" } else { "" };
        let expected = format!("{prefix}<ordinary>{}", format!("<{value}>").repeat(5));
        assert_eq!(out.stdout, expected.as_bytes());
        assert!(out.stderr.is_empty(), "{out:?}");
    }
}

#[test]
fn session_changes_are_live_and_stage_changes_are_isolated() {
    let out = run(
        r#"
fn change x {
    export RUSH_SAMPLE child
    let local = $env.RUSH_SAMPLE
    printf '<%s>' $x $local
}
let before = $env.RUSH_SAMPLE
export RUSH_SAMPLE 'session *'
change $env.RUSH_SAMPLE | cat
let after = $env.RUSH_SAMPLE
printf '<%s>' $before $after $env.RUSH_SAMPLE
"#,
        Some("parent"),
        false,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        out.stdout,
        b"<session *><child><parent><session *><session *>"
    );
}

#[test]
fn unset_is_not_resolved_by_check_or_an_ordinary_binding() {
    for statement in [
        "let x = $env.RUSH_SAMPLE",
        "if $env.RUSH_SAMPLE == '' {\n    printf hit\n}",
        "show $env.RUSH_SAMPLE",
        "show $env.RUSH_SAMPLE | cat",
        "printf '%s' $env.RUSH_SAMPLE",
    ] {
        let source = format!(
            "let env = (printf '%s' '{{\"RUSH_SAMPLE\":\"fallback\"}}').json()\nfn show x {{\n    printf '%s' $x\n}}\n{statement}\n"
        );
        let checked = run(&source, None, true);
        assert!(checked.status.success(), "{checked:?}");
        assert!(checked.stdout.starts_with("構文 OK".as_bytes()));
        for out in [
            run(&source, None, false),
            run(
                &format!("unset RUSH_SAMPLE\n{source}"),
                Some("secret"),
                false,
            ),
        ] {
            assert_eq!(out.status.code(), Some(2), "{statement}: {out:?}");
            assert!(out.stdout.is_empty());
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("未定義の環境変数"), "{err}");
            assert!(!err.contains("secret"));
        }
    }
}

#[test]
fn quoted_and_escaped_references_stay_literal() {
    let out = run(
        r#"
let text = '$env.RUSH_SAMPLE'
if text == "$env.RUSH_SAMPLE" {
    printf '<%s>' $text '$env.RUSH_SAMPLE' "$env.RUSH_SAMPLE" \$env.RUSH_SAMPLE
}
"#,
        None,
        false,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"<$env.RUSH_SAMPLE>".repeat(4));
}
