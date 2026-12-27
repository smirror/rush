use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
    time::Duration,
};
use tempfile::tempdir;
use wait_timeout::ChildExt;

fn run(dir: &Path, input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    if child
        .wait_timeout(Duration::from_secs(5))
        .unwrap()
        .is_none()
    {
        let _ = child.kill();
        child.wait().unwrap();
        panic!("rush did not return after {input:?}");
    }
    child.wait_with_output().unwrap()
}

#[test]
fn executes_quoted_arguments_and_two_stage_pipe() {
    let dir = tempdir().unwrap();
    let output = run(
        dir.path(),
        "printf '<%s>\\n' 'a b' ''\nprintf '%s' 'a b' | wc -c\nexit\n",
    );
    assert!(output.status.success(), "{output:?}");
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    assert_eq!(
        stdout.lines().map(str::trim).collect::<Vec<_>>(),
        ["<a b>", "<>", "3"]
    );
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn cd_affects_following_commands_and_exit_accepts_a_status() {
    let dir = tempdir().unwrap();
    let subdir = dir.path().join("two words");
    std::fs::create_dir(&subdir).unwrap();
    let output = run(dir.path(), "cd 'two words'\npwd\nexit 7\n");
    assert_eq!(output.status.code(), Some(7), "{output:?}");
    assert_eq!(
        Path::new(std::str::from_utf8(&output.stdout).unwrap().trim()),
        subdir.canonicalize().unwrap()
    );
}

#[test]
fn invalid_lines_do_not_start_even_the_first_process() {
    let dir = tempdir().unwrap();
    let output = run(
        dir.path(),
        "mkdir left |\nmkdir quoted 'x\nmkdir right | printf 'x\nmkdir third | cat | cat\nprintf ok\nexit\n",
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"ok");
    assert!(!output.stderr.is_empty());
    for marker in ["left", "quoted", "right", "third"] {
        assert!(!dir.path().join(marker).exists(), "started mkdir {marker}");
    }
}

#[test]
fn resumes_after_empty_input_and_failures() {
    let dir = tempdir().unwrap();
    let output = run(
        dir.path(),
        "\n   \nfalse\ncd missing\n./not-found\nprintf x | ./missing-right\nprintf recovered\nexit\n",
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"recovered");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("not-found") && stderr.contains("missing-right"),
        "{stderr}"
    );
}

#[test]
fn eof_returns_last_failure_without_writing_interactive_history() {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), "./missing\n\n");
    assert_eq!(output.status.code(), Some(127), "{output:?}");
    assert!(!dir.path().join(".rush_history").exists());
}

#[test]
fn exit_uses_the_rightmost_status_even_if_the_left_side_finishes_last() {
    let dir = tempdir().unwrap();
    let output = run(dir.path(), "sleep 0.1 | false\nexit\n");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}
