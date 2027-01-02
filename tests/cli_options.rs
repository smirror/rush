use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(dir)
        .env("HOME", dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn first_option_skips_scripts_and_startup_settings() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    // Loading this invalid rc would produce a diagnostic.
    fs::write(dir.join(".rushrc"), [0xff]).unwrap();
    for flag in ["--help", "--version"] {
        let info = run(dir, &[flag]);
        if flag == "--version" {
            assert_eq!(info, format!("rush {}\n", env!("CARGO_PKG_VERSION")));
        } else {
            for usage in [
                "rush --no-history",
                "rush FILE",
                "rush --check FILE",
                "rush ./--help",
                "rush ./--version",
            ] {
                assert!(info.contains(usage), "{info}");
            }
        }

        fs::write(dir.join(flag), "printf ran > marker").unwrap();
        assert_eq!(run(dir, &[flag]), info);
        assert_eq!(run(dir, &[flag, flag, "extra"]), info);
        assert!(!dir.join("marker").exists());

        run(dir, &["--check", flag]);
        assert!(!dir.join("marker").exists());
        run(dir, &[&format!("./{flag}")]);
        assert_eq!(fs::read(dir.join("marker")).unwrap(), b"ran");
        fs::remove_file(dir.join("marker")).unwrap();
    }
}

#[test]
fn options_after_script_name_are_literal_arguments() {
    let tmp = tempdir().unwrap();
    fs::write(
        tmp.path().join("task.rush"),
        r#"for item in argv {
    sh -c 'printf "<%s>" "$1"' sh $item
}"#,
    )
    .unwrap();
    assert_eq!(
        run(
            tmp.path(),
            &["task.rush", "--help", "--version", "--no-history"]
        ),
        "<--help><--version><--no-history>"
    );
}

#[test]
fn no_history_never_implicitly_runs_a_script() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("--no-history"), "printf ran > marker").unwrap();
    run(dir, &["--no-history"]);
    let output = Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(dir)
        .env("HOME", dir)
        .args(["--no-history", "./--no-history"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage: rush --no-history"));
    assert!(!dir.join("marker").exists());
    run(dir, &["./--no-history"]);
    assert_eq!(fs::read(dir.join("marker")).unwrap(), b"ran");
}
