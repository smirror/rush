use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn run(root: &Path, source: &str, args: &[&str]) -> Output {
    fs::write(root.join("test.rush"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(root.join("work"))
        .env("HOME", root.join("my [x]**? home"))
        .arg("../test.rush")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn dot_patterns_select_real_entries_at_every_level() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("work/.dir")).unwrap();
    for file in [
        "outside",
        "work/plain",
        "work/.a",
        "work/..real",
        "work/.dir/inside",
        "work/.dir/.nested",
    ] {
        fs::write(root.join(file), "").unwrap();
    }
    for (pattern, expected) in [
        (".*", "<..real><.a><.dir>"),
        (".?*", "<..real><.a><.dir>"),
        ("./.*", "<./..real><./.a><./.dir>"),
        (".*/*", "<.dir/inside>"),
        (".*/.*", "<.dir/.nested>"),
        ("*", "<plain>"),
        (". .. ./pl* ../out*", "<.><..><./plain><../outside>"),
        (r"'.*' .\*", "<.*><.*>"),
    ] {
        let output = run(root, &format!("printf '<%s>' {pattern}"), &[]);
        assert!(output.status.success(), "{pattern}: {output:?}");
        assert_eq!(output.stdout, expected.as_bytes(), "{pattern}");
    }
    fs::create_dir(root.join("work/empty")).unwrap();
    let output = run(root, "touch empty/.*", &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("一致するファイル"));
}

#[test]
fn home_is_one_literal_prefix_even_for_a_glob() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let home = root.join("my [x]**? home");
    fs::create_dir(&home).unwrap();
    fs::create_dir(root.join("work")).unwrap();
    fs::write(root.join("work/sample"), "content").unwrap();
    fs::write(home.join("one file.txt"), "").unwrap();
    let output = run(root, "mv sample ~\nprintf '<%s>' ~ ~/sample ~/*.txt", &[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(home.join("sample")).unwrap(), b"content");
    assert!(!root.join("work/~").exists());
    let h = home.display();
    assert_eq!(
        output.stdout,
        format!("<{h}><{h}/sample><{h}/one file.txt>").as_bytes()
    );
}

#[test]
fn only_direct_unquoted_arguments_use_the_current_home() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("work/new home")).unwrap();
    let output = run(
        root,
        r#"export HOME 'new home'
let path = '~/var'
printf '<%s>' ~ ~/x '~' "~/x" \~ \~/x ~user a~ $path ...$argv
printf data > ~"#,
        &["~", "~/argv", "~/.*"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        output.stdout,
        b"<new home><new home/x><~><~/x><~><~/x><~user><a~><~/var><~><~/argv><~/.*>"
    );
    assert_eq!(fs::read(root.join("work/~")).unwrap(), b"data");
}

#[test]
fn invalid_home_fails_before_launch() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("work")).unwrap();
    let sample = root.join("work/sample");
    fs::write(&sample, "safe").unwrap();
    let existing = root.join("work/ordinary-file");
    fs::write(&existing, "keep").unwrap();
    for setup in [
        "unset HOME",
        "export HOME ''",
        "export HOME missing",
        "export HOME ordinary-file",
    ] {
        let output = run(root, &format!("{setup}\nmv sample ~"), &[]);
        assert!(!output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("HOME"));
        assert_eq!(fs::read(&sample).unwrap(), b"safe");
        assert_eq!(fs::read(&existing).unwrap(), b"keep");
        assert!(!root.join("work/missing").exists());
        assert!(!root.join("work/~").exists());
    }
}

#[test]
fn glob_limits_apply_across_hidden_directories() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let work = root.join("work");
    fs::create_dir(&work).unwrap();
    fs::create_dir(root.join("entries")).unwrap();
    // 64 directories x 64 files without creating thousands of fixtures.
    for n in 0..64 {
        std::os::unix::fs::symlink("../entries", work.join(format!(".dir{n}"))).unwrap();
        fs::write(root.join(format!("entries/file{n}")), "").unwrap();
    }
    let output = run(root, "printf '%.1s' .*/*", &[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout.len(), 4096);
    fs::write(root.join("entries/extra"), "").unwrap();
    for (pattern, message) in [(".*/*", "4096"), (".*/**", "再帰 glob")] {
        let output = run(root, &format!("printf '%s' {pattern} > marker"), &[]);
        assert!(!output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
        assert!(!work.join("marker").exists());
    }
}
