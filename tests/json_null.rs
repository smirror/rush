use std::{fs, process::Command};
use tempfile::tempdir;

#[test]
fn invalid_arguments_stop_before_launch_or_redirect() {
    for (args, error) in [
        ("before $x after", "JSON の null"),
        ("...$pairs", "JSON の null"),
        ("$data.missing", "JSON に missing がありません"),
    ] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("out"), "keep").unwrap();
        fs::write(
            root.join("test.rush"),
            format!(
                r#"let data = (printf '%s' '{{"value":null}}').json()
let x = data.value
let pairs = (printf '%s' '["before",null,"after"]').json()
touch marker {args} > out
"#
            ),
        )
        .unwrap();
        let rush = || {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_rush"));
            cmd.current_dir(root).env("HOME", root);
            cmd
        };
        let check = rush().args(["--check", "test.rush"]).output().unwrap();
        assert!(check.status.success(), "{args}: {check:?}");
        let out = rush().arg("test.rush").output().unwrap();
        assert!(!out.status.success(), "{args}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(error),
            "{args}: {out:?}"
        );
        assert!(!root.join("marker").exists(), "{args}");
        assert_eq!(fs::read(root.join("out")).unwrap(), b"keep", "{args}");
    }
}
