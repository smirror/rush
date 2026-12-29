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
