use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn rush(dir: &Path, input: &str, check: bool) -> Output {
    fs::write(dir.join("script.rush"), input).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_rush"));
    if check {
        command.arg("--check");
    }
    command
        .arg("script.rush")
        .current_dir(dir)
        .env("HOME", dir)
        .env("TERM", "dumb")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn stdout_descriptors_preserve_literals_order_and_comparisons() {
    let script = r#"printf '<%s>' x 1>out
printf '<%s>' y 1>>out
printf '<%s>' x 1 >spaced
printf '<%s>' x '1'>quoted
printf '<%s>' x \1>escaped
printf '<%s>' a1>embedded
printf '<%s>' '1>' "3>" \&\> 3\> '2>&3' "&>" >literal
if 0 > 1 {
    '3>out' '&>out'
    "2>&3"
}
sh -c 'echo o; echo e >&2' >plain 2>&1
sh -c 'echo o; echo e >&2' 1>numbered 2>&1
sh -c 'echo o; echo e >&2' 2>&1 >plain_order
sh -c 'echo o; echo e >&2' 2>&1 1>numbered_order
if 1 > 0 {
    printf a 1>>compare
}
if 2>1 {
    printf b 1>>compare
}
if printf c 1>>header {
    true
}
"#;
    let dir = tempdir().unwrap();
    let read = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
    for check in [true, false] {
        let output = rush(dir.path(), script, check);
        assert!(output.status.success(), "{check}: {output:?}");
        assert_eq!(dir.path().join("out").exists(), !check);
    }
    for (name, expected) in [
        ("out", "<x><y>"),
        ("spaced", "<x><1>"),
        ("quoted", "<x><1>"),
        ("escaped", "<x><1>"),
        ("embedded", "<a1>"),
        ("literal", "<1>><3>><&>><3>><2>&3><&>>"),
        ("compare", "ab"),
        ("header", "c"),
    ] {
        assert_eq!(read(name), expected, "{name}");
    }
    assert_eq!(read("numbered"), read("plain"));
    assert_eq!(read("numbered_order"), read("plain_order"));
}

#[test]
fn compact_one_comparison_stays_rejected_without_effects() {
    for condition in ["1>0", "1> 0"] {
        let script = format!("touch ran\nif {condition} {{\n    touch body\n}}\n");
        for check in [true, false] {
            let dir = tempdir().unwrap();
            let output = rush(dir.path(), &script, check);
            let case = format!("{script:?} check={check}: {output:?}");
            assert!(!output.status.success(), "{case}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("空白"), "{case}");
            for name in ["ran", "body", "0"] {
                assert!(!dir.path().join(name).exists(), "{case}");
            }
        }
    }
}

#[test]
fn unsupported_descriptors_fail_before_any_effect() {
    const OTHER: &str = "未対応のリダイレクト";
    const MERGE: &str = "標準エラーの複製は 2>&1 のみ";
    let mut scripts = vec![("if touch ran 3>>out {\ntrue\n}\n".to_owned(), OTHER)];
    for (op, expected) in [
        ("3>out", OTHER),
        ("0>out", OTHER),
        ("10>>keep", OTHER),
        ("&>out", OTHER),
        ("&>keep", OTHER),
        ("&>>keep", OTHER),
        ("1>&2", OTHER),
        (">&2", OTHER),
        ("0<keep", OTHER),
        ("2>&3", MERGE),
        ("2>&12", MERGE),
    ] {
        for script in [
            "touch ran >keep OP\n",
            "let r = touch ran >keep OP\n",
            "touch ran\nprintf x OP\n",
            "touch ran\nfn bad {\nprintf x OP\n}\nbad 1>keep\n",
            "touch ran\nfalse && printf x OP\n",
            "touch ran\nif 0 > 1 {\nprintf x OP\n}\n",
            "touch ran\ntry: printf x OP\n",
            "touch ran\nlet r = (printf x OP).stdout\n",
            "touch ran\nlet r = spawn printf x OP\n",
            "touch ran\nfor x in stream lines printf x OP {\ntrue\n}\n",
        ] {
            scripts.push((script.replace("OP", op), expected));
        }
    }
    for (script, expected) in scripts {
        for check in [true, false] {
            let dir = tempdir().unwrap();
            fs::write(dir.path().join("keep"), "before").unwrap();
            let output = rush(dir.path(), &script, check);
            let case = format!("{script:?} check={check}: {output:?}");
            assert!(!output.status.success(), "{case}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(expected), "{case}");
            assert_eq!(fs::read(dir.path().join("keep")).unwrap(), b"before");
            assert!(!dir.path().join("ran").exists(), "{case}");
            assert!(!dir.path().join("out").exists(), "{case}");
        }
    }
}

#[test]
fn missing_stdout_descriptor_targets_fail_before_any_effect() {
    for op in ["1>", "1>>"] {
        for script in [
            "touch ran\nprintf x OP\n",
            "exit 0\nprintf x OP\n",
            "touch ran >keep\nprintf x OP | cat\n",
            "touch ran\nprintf x OP >keep\n",
            "touch ran\nfalse && printf x OP\n",
            "touch ran\nif 0 > 1 {\nprintf x OP\n}\n",
            "touch ran\nfn bad {\nprintf x OP\n}\nbad >keep\n",
            "touch ran\ntry: printf x OP\n",
            "touch ran\nlet r = (printf x OP).stdout\n",
            "touch ran\nlet r = spawn printf x OP\n",
            "touch ran\nfor x in stream lines printf x OP {\ntrue\n}\n",
        ] {
            let script = script.replace("OP", op);
            for check in [true, false] {
                let dir = tempdir().unwrap();
                fs::write(dir.path().join("keep"), "before").unwrap();
                let output = rush(dir.path(), &script, check);
                let case = format!("{script:?} check={check}: {output:?}");
                assert!(!output.status.success(), "{case}");
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(stderr.contains("ファイル名が必要です"), "{case}");
                assert_eq!(fs::read(dir.path().join("keep")).unwrap(), b"before");
                assert!(!dir.path().join("ran").exists(), "{case}");
            }
        }
    }
}

#[test]
fn exit_accepts_only_byte_statuses_in_both_contexts() {
    let stage = |body: &str| format!("fn e {{\n{body}\n}}\nprintf x | e\n");
    for value in ["-1", "256", "257", "99999999999999999999", "text"] {
        let body = format!("exit {value}");
        for script in [format!("{body}\n"), stage(&body)] {
            let dir = tempdir().unwrap();
            let output = rush(dir.path(), &script, false);
            let case = format!("{script:?}: {output:?}");
            assert!(!output.status.success(), "{case}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("usage: exit [status]"), "{case}");
        }
    }
    for (body, code) in [
        ("exit 0", 0),
        ("exit 255", 255),
        ("sh -c 'exit 7'\nexit", 7),
    ] {
        for script in [format!("{body}\n"), stage(body)] {
            let dir = tempdir().unwrap();
            let output = rush(dir.path(), &script, false);
            assert_eq!(output.status.code(), Some(code), "{script:?}: {output:?}");
        }
    }
}
