use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn run(dir: &Path, home: Option<&str>, source: &str, args: &[&str]) -> Output {
    fs::write(dir.join("case.rush"), source).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_rush"));
    command
        .current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .arg("case.rush")
        .args(args)
        .stdin(Stdio::null());
    if let Some(home) = home {
        command.env("HOME", home);
    }
    command.output().unwrap()
}

fn fields(output: &Output) -> Vec<String> {
    assert!(output.status.success(), "{output:?}");
    std::str::from_utf8(&output.stdout)
        .unwrap()
        .split_terminator('\0')
        .map(str::to_owned)
        .collect()
}

#[test]
fn absolute_and_relative_home_receive_the_file() {
    for relative in [false, true] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let home = dir.join("my home");
        fs::create_dir(&home).unwrap();
        fs::write(dir.join("sample"), b"a\0\xff\n").unwrap();
        let value = if relative {
            "my home"
        } else {
            home.to_str().unwrap()
        };
        let result = run(dir, Some(value), "mv sample ~", &[]);
        assert!(result.status.success(), "{result:?}");
        assert!(!dir.join("sample").exists());
        assert_eq!(fs::read(home.join("sample")).unwrap(), b"a\0\xff\n");
    }
}

#[test]
fn relative_home_uses_the_directory_after_cd() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let sub = dir.join("sub");
    let home = sub.join("home dir");
    fs::create_dir_all(&home).unwrap();
    fs::write(sub.join("sample"), b"original").unwrap();
    let result = run(
        dir,
        Some("home dir"),
        "cd sub\nprintf '%s\\0' ~ ~/new.txt\nmv sample ~",
        &[],
    );
    let got = fields(&result);
    assert_eq!(got.len(), 2, "{got:?}");
    let expected = fs::canonicalize(&home).unwrap();
    let first = Path::new(&got[0]);
    assert!(first.is_absolute());
    assert_eq!(fs::canonicalize(first).unwrap(), expected);
    let second = Path::new(&got[1]);
    assert!(second.is_absolute());
    assert_eq!(second.file_name().unwrap(), "new.txt");
    assert_eq!(
        fs::canonicalize(second.parent().unwrap()).unwrap(),
        expected
    );
    assert!(!home.join("new.txt").exists());
    assert!(!sub.join("sample").exists());
    assert_eq!(fs::read(home.join("sample")).unwrap(), b"original");
}

#[test]
fn only_unquoted_current_user_tilde_expands() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let home = dir.join("home *?[x] space");
    fs::create_dir(&home).unwrap();
    let home = home.to_str().unwrap();
    let result = run(
        dir,
        Some(home),
        r#"printf '%s\0' ~ ~/not/yet a~ '~' "~" \~ '~/x' ~nobody ~nobody/path"#,
        &[],
    );
    let suffix = format!("{home}/not/yet");
    assert_eq!(
        fields(&result),
        [
            home,
            suffix.as_str(),
            "a~",
            "~",
            "~",
            "~",
            "~/x",
            "~nobody",
            "~nobody/path",
        ]
    );
    assert!(!Path::new(&suffix).exists());
}

#[test]
fn data_strings_are_not_reinterpreted() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("list"), b"~/list\0").unwrap();
    let result = run(
        dir,
        Some("missing"),
        r"export LITERAL '~/env'
printf '%s\0' $env.LITERAL
for item in argv {
    printf '%s\0' $item
}
for path in (cat list).paths0() {
    printf '%s\0' $path
}",
        &["~", "~/argv"],
    );
    assert_eq!(fields(&result), ["~/env", "~", "~/argv", "~/list"]);
}

#[test]
fn session_home_is_read_when_the_command_runs() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let second = dir.join("second home");
    fs::create_dir(&second).unwrap();
    let source = format!(
        "export HOME '{}'\nprintf '%s\\0' ~\nunset HOME\nsh -c 'echo ran > marker' sh ~",
        second.display()
    );
    let result = run(dir, Some("missing"), &source, &[]);
    assert!(!result.status.success(), "{result:?}");
    assert_eq!(
        result.stdout,
        format!("{}\0", second.display()).into_bytes()
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("HOME"));
    assert!(!dir.join("marker").exists());
}

#[test]
fn invalid_home_fails_before_launch() {
    for case in 0..6 {
        for source in ["mv sample ~", "sh -c 'echo ran > marker' sh ~/new.txt"] {
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            fs::write(dir.join("sample"), b"original").unwrap();
            fs::write(dir.join("plain"), b"keep").unwrap();
            let home: Option<String> = match case {
                0 => None,
                1 => Some(String::new()),
                2 => Some("missing".into()),
                3 => Some(dir.join("missing").to_str().unwrap().into()),
                4 => Some("plain".into()),
                _ => Some(dir.join("plain").to_str().unwrap().into()),
            };
            let result = run(dir, home.as_deref(), source, &[]);
            assert!(!result.status.success(), "{home:?}: {result:?}");
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("HOME"),
                "{home:?}: {result:?}"
            );
            assert_eq!(fs::read(dir.join("sample")).unwrap(), b"original");
            assert_eq!(fs::read(dir.join("plain")).unwrap(), b"keep");
            assert!(!dir.join("missing").exists());
            assert!(!dir.join("marker").exists());
        }
    }
}

#[test]
fn glob_suffix_treats_home_literally() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let home = dir.join("home*[x]");
    let decoy = dir.join("homeyx");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&decoy).unwrap();
    fs::write(home.join("b.txt"), b"").unwrap();
    fs::write(home.join("a.txt"), b"").unwrap();
    fs::write(decoy.join("decoy.txt"), b"").unwrap();
    let value = home.to_str().unwrap();
    let result = run(dir, Some(value), r"printf '%s\0' ~/*.txt", &[]);
    assert_eq!(
        fields(&result),
        [format!("{value}/a.txt"), format!("{value}/b.txt")]
    );
}

#[test]
fn quoted_suffix_keeps_spaces() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let home = dir.join("my home");
    fs::create_dir(&home).unwrap();
    let value = home.to_str().unwrap();
    let result = run(
        dir,
        Some(value),
        r#"printf '%s\0' ~/"suffix with spaces""#,
        &[],
    );
    assert_eq!(fields(&result), [format!("{value}/suffix with spaces")]);
}

#[test]
fn session_save_and_restore_reject_tilde_paths() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let home = dir.join("home");
    fs::create_dir(&home).unwrap();
    let value = home.to_str().unwrap();
    for source in ["session save home/state", "session restore home/state"] {
        let result = run(dir, Some(value), source, &[]);
        assert!(result.status.success(), "{source}: {result:?}");
    }
    let state = fs::read(home.join("state")).unwrap();
    for source in [
        "session save ~/state",
        "session save ~/fresh",
        "session restore ~/state",
    ] {
        let result = run(dir, Some(value), source, &[]);
        assert!(!result.status.success(), "{source}: {result:?}");
        assert_eq!(fs::read(home.join("state")).unwrap(), state);
        assert!(!home.join("fresh").exists());
        assert!(!dir.join("~").exists());
    }
}

#[test]
fn home_arguments_never_name_executables() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let home = dir.join("home");
    fs::create_dir(&home).unwrap();
    let mark = home.join("mark");
    fs::write(&mark, "#!/bin/sh\necho ran > marker\n").unwrap();
    fs::set_permissions(&mark, fs::Permissions::from_mode(0o755)).unwrap();
    let value = home.to_str().unwrap();
    for source in [
        "pin p ~/mark",
        "alias save pin p\nsave ~/mark",
        "alias save pin p\nsave ~/mar*",
        "alias run ~/mark\nrun",
        "alias run ~/mar*\nrun",
    ] {
        let result = run(dir, Some(value), source, &[]);
        assert!(!result.status.success(), "{source}: {result:?}");
        assert!(!dir.join("marker").exists(), "{source}");
    }
    let result = run(dir, Some(value), "alias pin printf\npin '%s\\0' ~", &[]);
    assert_eq!(fields(&result), [value]);
    // Control: a directly written path through the same alias does run.
    let result = run(dir, Some(value), "alias save pin p\nsave ./home/mark", &[]);
    assert!(result.status.success(), "{result:?}");
    assert!(dir.join("marker").exists());
}

#[test]
fn unexecuted_commands_do_not_check_home() {
    for home in [None, Some(""), Some("missing"), Some("plain")] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("plain"), b"keep").unwrap();
        let result = run(dir, home, "true || echo ~", &[]);
        assert!(result.status.success(), "{result:?}");
        assert!(result.stdout.is_empty(), "{result:?}");
        assert!(!String::from_utf8_lossy(&result.stderr).contains("HOME"));
        let result = run(dir, home, "false && echo ~/x", &[]);
        assert!(result.stdout.is_empty(), "{result:?}");
        assert!(!String::from_utf8_lossy(&result.stderr).contains("HOME"));
    }
}
