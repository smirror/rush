use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn run(root: &Path, source: &str, args: &[&str]) -> Output {
    fs::write(root.join("test.rush"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(root)
        .env("HOME", root)
        .arg("test.rush")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn cd_accepts_a_quoted_directory_and_defaults_to_home() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("a b")).unwrap();
    fs::write(root.join("a b/data"), "inside").unwrap();
    fs::write(root.join("data"), "home").unwrap();
    let out = run(root, "try: cd 'a b'\ncat data\ntry: cd\ncat data", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"insidehome");
}

#[test]
fn cd_checks_argument_count_after_alias_and_spread_expansion() {
    for command in ["cd a b", "cd ...$argv", "go b"] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("a")).unwrap();
        for file in ["data", "a/data"] {
            fs::write(root.join(file), file).unwrap();
        }
        let source = format!("alias go='cd a'\ntry: {command}\nprintf changed > data");
        let out = run(root, &source, &["a", "b"]);
        assert_eq!(out.status.code(), Some(1), "{command}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("usage: cd [DIR]"));
        for file in ["data", "a/data"] {
            assert_eq!(fs::read_to_string(root.join(file)).unwrap(), file);
        }

        // Handle the same failure so the next command can observe the directory.
        let source = format!("alias go='cd a'\n{command} || cat data");
        let out = run(root, &source, &["a", "b"]);
        assert!(out.status.success(), "{command}: {out:?}");
        assert_eq!(out.stdout, b"data", "{command}: {out:?}");
    }
}
