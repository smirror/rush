use std::{fs, process::Command};
use tempfile::tempdir;

fn check(source: &str, code: i32, stdout: &[u8], stderr: &[u8], file: &[u8]) {
    let root = tempdir().unwrap();
    let work = root.path().join("work");
    let home = root.path().join("home");
    fs::create_dir(&work).unwrap();
    fs::create_dir(&home).unwrap();
    fs::create_dir(work.join("sub")).unwrap();
    fs::write(work.join("sub/place"), b"sub").unwrap();
    fs::write(work.join("place"), b"work").unwrap();
    fs::write(work.join("out"), b"old").unwrap();
    fs::write(work.join("test.rush"), source).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rush"))
        .arg("test.rush")
        .current_dir(&work)
        .env("HOME", home)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(code), "{source}\n{result:?}");
    assert_eq!(result.stdout, stdout, "{source}\n{result:?}");
    assert_eq!(result.stderr, stderr, "{source}\n{result:?}");
    assert_eq!(fs::read(work.join("out")).unwrap(), file, "{source}");
    for path in ["wrong", "sub/wrong"] {
        assert!(!work.join(path).exists(), "{source} wrote {path}");
    }
}

const FAIL: &str = "fn fail {\nprintf start\ntry: sh -c 'exit 23'\ntouch wrong\n}\n";
const DIAG: &[u8] = "rush: 3 行目: try: 終了コード 23\n".as_bytes();

// #26: an evaluated function is still a caller-context call on either side.
#[test]
fn logical_calls_preserve_try_and_exit() {
    for call in [
        "CALL",
        "CALL && touch wrong",
        "CALL || touch wrong",
        "true && CALL",
        "false || CALL",
    ] {
        let source = format!("{FAIL}{}\ntouch wrong\n", call.replace("CALL", "fail"));
        check(&source, 23, b"start", DIAG, b"old");
        let source = format!(
            "fn quit {{\nexit 7\ntouch wrong\n}}\n{}\ntouch wrong\n",
            call.replace("CALL", "quit")
        );
        check(&source, 7, b"", b"", b"old");
    }
}

#[test]
fn logical_calls_share_cwd_but_respect_status_and_skips() {
    for call in [
        "movein",
        "movein && true",
        "movein || false",
        "true && movein",
        "false || movein",
    ] {
        let source = format!("fn movein {{\ncd sub\n}}\n{call}\ncat place\n");
        check(&source, 0, b"sub", b"", b"old");
    }
    check(
        "fn decline {\nreturn 17\ntouch wrong\n}\nfn skipped {\ntouch wrong\nexit 7\n}\n\
         false && skipped\ntrue || skipped\ndecline || printf handled\nprintf next\n",
        0,
        b"handlednext",
        b"",
        b"old",
    );
}

#[test]
fn gated_functions_bind_original_atoms_without_expanding_them() {
    check(
        "fn emit x {\nprintf '<%s>' $x\n}\nlet v = 'a b'\n\
         true && emit 'left | && right' && emit v\nfalse || emit '~'\ntrue || emit missing\n",
        0,
        b"<left | && right><a b><~>",
        b"",
        b"old",
    );
}

// #39: only the inner try should report, even with an outer try.
#[test]
fn redirected_try_stops_the_caller() {
    for outer in ["", "try: "] {
        for (redirect, stdout, stderr, file) in [
            (">", &b""[..], DIAG, &b"start"[..]),
            (">>", b"", DIAG, b"oldstart"),
            ("2>", b"start", b"", DIAG),
        ] {
            let source = format!("{FAIL}{outer}fail {redirect} out\ntouch wrong\n");
            check(&source, 23, stdout, stderr, file);
        }
    }
}

#[test]
fn byte_input_preserves_failure_but_not_an_ordinary_return() {
    for outer in ["", "try: "] {
        let source = format!("{FAIL}let r = printf data\n{outer}fail <<< $r.stdout\ntouch wrong\n");
        check(&source, 23, b"start", DIAG, b"old");
    }
    check(
        "fn decline {\nreturn 23\n}\nlet r = printf data\ndecline <<< $r.stdout || printf ok\n",
        0,
        b"ok",
        b"",
        b"old",
    );
}

#[test]
fn nested_redirected_try_stops_both_callers() {
    let source = format!("{FAIL}fn wrap {{\nfail > out\ntouch wrong\n}}\ntry: wrap\ntouch wrong\n");
    check(&source, 23, b"", DIAG, b"start");
    let source = source.replace("try: wrap", "try: wrap >> out || touch wrong");
    check(&source, 23, b"", DIAG, b"start");
}

#[test]
fn redirected_return_continues_and_successful_cd_is_isolated() {
    check(
        "fn decline {\nprintf before\nreturn 17\ntouch wrong\n}\ndecline > out\nprintf after\n",
        0,
        b"after",
        b"",
        b"before",
    );
    check(
        "fn movein {\ncd sub\ncat place\n}\ntry: movein > out\nmovein >> out\ncat place\n",
        0,
        b"work",
        b"",
        b"subsub",
    );
}

#[test]
fn real_pipelines_isolate_functions_and_use_last_stage_status() {
    for (call, expected) in [
        ("fail | cat && printf ok", &b"startok"[..]),
        ("true | fail || printf handled", b"starthandled"),
    ] {
        check(&format!("{FAIL}{call}\n"), 0, expected, DIAG, b"old");
    }
    check(
        "fn movein {\ncd sub\ncat place\n}\nmovein | cat && cat place\n",
        0,
        b"subwork",
        b"",
        b"old",
    );
}

#[test]
fn capture_keeps_try_failure_in_the_result() {
    let source =
        format!("{FAIL}let r = fail\ncat <<< $r.stdout\ncat <<< $r.stderr\nprintf %s $r.status\n");
    check(
        &source,
        0,
        &[&b"start"[..], DIAG, b"23"].concat(),
        b"",
        b"old",
    );
}
