//! Test stdout failures without racing a fast downstream command.
use nix::poll::{PollFd, PollFlags, poll};
use std::{
    fs,
    io::{self, Read},
    os::fd::AsFd,
    process::{Child, Command, Output, Stdio},
    time::Duration,
};
use tempfile::tempdir;
use wait_timeout::ChildExt;

const PIN: &str = r#"pin rows printf '[{"x":1}]'"#;

fn finish(mut child: Child) -> Output {
    if child
        .wait_timeout(Duration::from_secs(5))
        .unwrap()
        .is_none()
    {
        let _ = child.kill();
        child.wait().unwrap();
        panic!("rush did not finish after the reader closed");
    }
    child.wait_with_output().unwrap()
}

#[test]
fn closed_pipe_is_a_builtin_failure_even_if_stderr_is_closed() {
    let home = tempdir().unwrap();
    let script = home.path().join("test.rush");
    for (source, status) in [
        (PIN, 1),
        ("true\nflow", 1),
        ("true\ntimeline", 1),
        ("cd ..\ndirs", 1),
        ("pin p printf x || exit 42", 42),
        ("pin || exit 42", 42),
        ("true &\njobs", 1),
    ] {
        fs::write(&script, source).unwrap();
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let child = Command::new(env!("CARGO_BIN_EXE_rush"))
            .current_dir(home.path())
            .env("HOME", home.path())
            .arg(&script)
            .stdout(writer.try_clone().unwrap())
            .stderr(writer)
            .spawn()
            .unwrap();
        assert_eq!(finish(child).status.code(), Some(status), "{source}");
    }
}

#[test]
fn table_handles_a_reader_closing_after_pin() {
    let home = tempdir().unwrap();
    let script = home.path().join("test.rush");
    // cat holds the script at the boundary until we release stdin.
    fs::write(
        &script,
        format!("{PIN}\ncat\ntry: table rows json\nexit 42"),
    )
    .unwrap();
    for close in [false, true] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rush"))
            .current_dir(home.path())
            .env("HOME", home.path())
            .arg(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if close {
            let mut reader = child.stdout.take().unwrap();
            let mut fds = [PollFd::new(reader.as_fd(), PollFlags::POLLIN)];
            assert_eq!(poll(&mut fds, 5000u16).unwrap(), 1);
            let mut line = [0; 19];
            reader.read_exact(&mut line).unwrap();
            assert_eq!(&line, b"[pin rows] 9 bytes\n");
        }
        drop(child.stdin.take());
        let result = finish(child);
        if close {
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            let errors = String::from_utf8_lossy(&result.stderr);
            assert!(errors.contains("stdout:") && !errors.contains("panicked"));
        } else {
            assert_eq!(result.status.code(), Some(42));
            assert_eq!(result.stdout, b"[pin rows] 9 bytes\nx\n1\n");
            assert!(result.stderr.is_empty());
        }
    }
}
