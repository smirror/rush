use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
    time::Duration,
};
use tempfile::tempdir;
use wait_timeout::ChildExt;

#[derive(Clone, Copy, Debug)]
enum Source {
    Script,
    Redirect,
    Pipe,
}

fn run(dir: &Path, input: &str) -> Output {
    run_from(dir, input, Source::Pipe)
}

fn run_from(dir: &Path, input: &str, source: Source) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rush"));
    let script = dir.join("script.rush");
    if !matches!(source, Source::Pipe) {
        std::fs::write(&script, input).unwrap();
    }
    match source {
        Source::Script => command.arg(script).stdin(Stdio::null()),
        Source::Redirect => command.stdin(std::fs::File::open(script).unwrap()),
        Source::Pipe => command.stdin(Stdio::piped()),
    };
    let mut child = command
        .current_dir(dir)
        .env("HOME", dir)
        .env("TERM", "dumb")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes()).unwrap();
    }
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
fn try_stops_only_on_unhandled_failure_across_script_sources() {
    for (body, code) in [
        ("if true {\ntry: sh -c 'exit 37'\ntouch inside\n}", 37),
        ("try: false", 1),
        ("try: true", 0),
        ("false", 0),
        ("try: false || true", 0),
    ] {
        for source in [Source::Script, Source::Redirect, Source::Pipe] {
            let dir = tempdir().unwrap();
            let output = run_from(dir.path(), &format!("{body}\ntouch after\n"), source);
            let case = format!("{source:?} {body:?}: {output:?}");
            assert_eq!(output.status.code(), Some(code), "{case}");
            assert!(!dir.path().join("inside").exists(), "{case}");
            assert_eq!(dir.path().join("after").exists(), code == 0, "{case}");
            let stderr = std::str::from_utf8(&output.stderr).unwrap();
            if code == 0 {
                assert!(stderr.is_empty(), "{case}");
            } else {
                assert_eq!(stderr.lines().count(), 1, "{case}");
                let diagnosis = format!("try: 終了コード {code}");
                assert!(stderr.trim_end().ends_with(&diagnosis), "{case}");
            }
        }
    }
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
        "mkdir left |\nmkdir quoted 'x\nmkdir right | printf 'x\nmkdir third | cat | cat >\nprintf ok\nexit\n",
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"ok");
    assert!(!output.stderr.is_empty());
    for marker in ["left", "quoted", "right", "third"] {
        assert!(!dir.path().join(marker).exists(), "started mkdir {marker}");
    }
}

#[test]
fn binary_pipeline_redirects_and_short_circuits() {
    let dir = tempdir().unwrap();
    let bytes = [0, 255, 0x80, 10].repeat(50000);
    std::fs::write(dir.path().join("in"), &bytes).unwrap();
    let output = run(
        dir.path(),
        concat!(
            "cat < in | cat | cat > 'out data'\n",
            "false && printf bad >> 'out data' || printf ok >> 'out data'\n",
            "true || printf bad > bad\n",
            "ls missing1 2>errors\nls missing2 2>>errors\n",
            "ls missing3 2>&1 | cat > combined\n",
            "yes | head -n 1 | wc -l\nexit\n"
        ),
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(std::str::from_utf8(&output.stdout).unwrap().trim(), "1");
    let read = |name| std::fs::read(dir.path().join(name)).unwrap();
    assert_eq!(read("out data"), [bytes.as_slice(), b"ok"].concat());
    assert!(!dir.path().join("bad").exists());
    let errors = String::from_utf8(read("errors")).unwrap();
    assert!(errors.contains("missing1") && errors.contains("missing2"));
    assert!(
        String::from_utf8(read("combined"))
            .unwrap()
            .contains("missing3")
    );
}

#[test]
fn expands_only_executed_branches_after_the_previous_command() {
    let dir = tempdir().unwrap();
    let output = run(
        dir.path(),
        "true || echo $unset\nfalse && cat @file:absent\npin test printf sample && cat @file:test\n",
    );
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert!(output.stdout.ends_with(b"sample"));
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
