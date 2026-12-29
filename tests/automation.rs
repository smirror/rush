use std::{
    fs,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn run(dir: &std::path::Path, source: &str, args: &[&str]) -> Output {
    fs::write(dir.join("report.rush"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(dir)
        .env("HOME", dir)
        .arg("report.rush")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn argv_is_not_shell_syntax() {
    let tmp = tempdir().unwrap();
    let args = [
        "two words",
        "",
        "a\nb",
        "--literal",
        "*",
        "@x",
        ">",
        "$z",
        "|",
        "猫",
    ];
    for inputs in [args.as_slice(), &[]] {
        let r = run(
            tmp.path(),
            r"for item in argv {
    printf '%s\0' $item
}",
            inputs,
        );
        assert!(r.status.success(), "{r:?}");
        assert_eq!(
            r.stdout,
            inputs
                .iter()
                .flat_map(|s| s.bytes().chain([0]))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn issue_report_changes_only_arguments() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let report = r"for file in argv {
    let r = cat < $file
    if r.status == 0 {
        pin-from rows r.stdout
        table rows json
        for row in r.json() {
            printf '<%s>\n' $row.name
        }
    } else {
        exit $r.status
    }
}";
    fs::write(dir.join("report.rush"), report).unwrap();
    fs::write(
        dir.join("cat"),
        "#!/bin/sh\necho once >> count\nexec /bin/cat\n",
    )
    .unwrap();
    fs::set_permissions(dir.join("cat"), fs::Permissions::from_mode(0o700)).unwrap();
    for (file, name) in [("June sales.json", "A B"), ("July.json", "猫")] {
        fs::write(dir.join(file), format!(r#"[{{"name":"{name}"}}]"#)).unwrap();
        let r = Command::new(env!("CARGO_BIN_EXE_rush"))
            .current_dir(dir)
            .env("HOME", dir)
            .env(
                "PATH",
                std::env::join_paths([
                    dir,
                    std::path::Path::new("/usr/bin"),
                    std::path::Path::new("/bin"),
                ])
                .unwrap(),
            )
            .args(["report.rush", file])
            .output()
            .unwrap();
        assert!(r.status.success(), "{r:?}");
        let text = String::from_utf8(r.stdout).unwrap();
        assert!(
            text.contains("name")
                && text.matches(name).count() == 2
                && text.ends_with(&format!("<{name}>\n")),
            "{text}"
        );
    }
    assert_eq!(fs::read(dir.join("count")).unwrap(), b"once\nonce\n");
}

#[test]
fn reuse_captured_bytes_once() {
    for capture in [
        "let r = ./producer",
        "let job = spawn ./producer\nlet r = await job",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        use std::os::unix::fs::PermissionsExt;
        let tool = dir.join("producer");
        fs::write(&tool, "#!/bin/sh\necho once >> count\nprintf 'a\\000\\377\\n'\nprintf 'e\\000\\376\\n' >&2\nexit 17\n").unwrap();
        fs::set_permissions(tool, fs::Permissions::from_mode(0o700)).unwrap();
        let result=run(dir,&format!("{capture}\npin-from out r.stdout\npin-from err r.stderr\ncat @file:out > out\ncat @file:err > err\nexit $r.status"),&[]);
        assert_eq!(result.status.code(), Some(17), "{result:?}");
        for (file, data) in [
            ("out", b"a\0\xff\n".as_slice()),
            ("err", b"e\0\xfe\n"),
            ("count", b"once\n"),
        ] {
            assert_eq!(fs::read(dir.join(file)).unwrap(), data);
        }
    }
}

#[test]
fn pin_limits_preserve_existing_bytes() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut source = String::from("let r = printf original\n");
    for i in 0..16 {
        source += &format!("pin-from p{i} r.stdout\n");
    }
    source+="pin-from extra r.stdout || echo full\nlet big = head -c 4194305 /dev/zero\npin-from p0 big.stdout || echo large\npin-from p0 r.status || echo wrong\ncat @file:p0 @file:p15";
    let result = run(dir, &source, &[]);
    assert!(
        result.status.success()
            && result
                .stdout
                .ends_with(b"full\nlarge\nwrong\noriginaloriginal"),
        "{result:?}"
    );
}
