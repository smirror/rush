use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(root: &Path, script: &str) -> String {
    fs::write(root.join("test.rush"), script).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(root)
        .env_clear()
        .env("TMPDIR", std::env::temp_dir())
        .env("TMP", std::env::temp_dir())
        .env("TEMP", std::env::temp_dir())
        .env("HOME", root)
        .env("PATH", "/usr/bin:/bin")
        .env("PWD", "inherited")
        .env("OLDPWD", "older")
        .stdin(Stdio::null())
        .arg("test.rush")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let absolute = root.canonicalize().unwrap();
    // `dirs` prints paths with Rust's Debug escaping, unlike /bin/pwd.
    String::from_utf8(out.stdout)
        .unwrap()
        .replace(&format!("{:?}", absolute.join("gone")), "\"ROOT/gone\"")
        .replace(absolute.to_str().unwrap(), "ROOT")
}

#[test]
fn physical_paths_replace_overrides_and_unsets() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join("two words")).unwrap();
    symlink("two words", dir.path().join("link")).unwrap();
    let output = run(
        dir.path(),
        r#"
fn show {
    /bin/pwd
    echo $env.PWD $env.OLDPWD
    printenv PWD
    printenv OLDPWD
}
echo $env.PWD $env.OLDPWD
export PWD fake
unset OLDPWD
cd link
show
unset PWD
export OLDPWD fake
jump 1
show
"#,
    );
    assert_eq!(
        output,
        "inherited older\nROOT/two words\nROOT/two words ROOT\nROOT/two words\nROOT\nROOT\nROOT ROOT/two words\nROOT\nROOT/two words\n"
    );
}

#[test]
fn failed_changes_preserve_history_and_overrides() {
    let dir = tempdir().unwrap();
    let output = run(
        dir.path(),
        r#"
mkdir gone
cd gone
cd ..
rmdir gone
export PWD manual
export OLDPWD previous
cd missing || echo failed
jump 1 || echo failed
/bin/pwd
dirs
echo $env.PWD $env.OLDPWD
printenv PWD
printenv OLDPWD
"#,
    );
    assert_eq!(
        output,
        "failed\nfailed\nROOT\n1 \"ROOT/gone\"\nmanual previous\nmanual\nprevious\n"
    );
}

#[test]
fn function_stage_and_capture_change_only_their_own_directories() {
    let dir = tempdir().unwrap();
    let output = run(
        dir.path(),
        r#"
mkdir sub
cd sub
fn moveup {
    cd ..
    printf '<%s>' $env.PWD $env.OLDPWD
}
moveup | cat
let result = moveup
let text = result.text()
printf '%s' $text
printf '<%s>' $env.PWD $env.OLDPWD
/bin/pwd
"#,
    );
    assert_eq!(
        output,
        "<ROOT><ROOT/sub><ROOT><ROOT/sub><ROOT/sub><ROOT>ROOT/sub\n"
    );
}

#[test]
fn can_leave_a_deleted_directory() {
    let dir = tempdir().unwrap();
    let output = run(
        dir.path(),
        r#"
mkdir doomed
cd doomed
rmdir ../doomed
cd
/bin/pwd
echo $env.PWD
printenv PWD
printenv OLDPWD || echo absent
"#,
    );
    assert_eq!(output, "ROOT\nROOT\nROOT\nabsent\n");
}
