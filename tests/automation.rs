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
fn invalid_argv_stops_before_the_first_statement() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("script.rush"), "printf started > marker").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(dir)
        .env("HOME", dir)
        .args(["script.rush", "valid"])
        .arg(std::ffi::OsStr::from_bytes(b"bad\xff"))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("UTF-8"));
    assert!(!dir.join("marker").exists());
}

// Run the published example itself so its failure handling cannot drift.
fn report() -> &'static str {
    include_str!("../docs/automation.md")
        .split_once("```text\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0
}

#[test]
fn report_stops_before_mixing_inputs_on_pin_or_table_failure() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    for name in ["first", "second", "third"] {
        fs::write(dir.join(name), format!(r#"[{{"name":"{name}"}}]"#)).unwrap();
    }
    let files = ["first", "second", "third"];
    let result = run(dir, report(), &files);
    assert!(result.status.success(), "{result:?}");
    let out = String::from_utf8(result.stdout).unwrap();
    for name in files {
        assert_eq!(out.matches(name).count(), 2, "{out}");
    }
    for (size, diagnostic) in [(4 * 1024 * 1024, "4 MiB"), (256 * 1024, "256 KiB")] {
        // Valid JSON just over the respective limit, not a parse failure.
        fs::write(
            dir.join("second"),
            format!(r#"[{{"name":"second"}}]{}"#, " ".repeat(size)),
        )
        .unwrap();
        let result = run(dir, report(), &files);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(diagnostic),
            "{result:?}"
        );
        let out = String::from_utf8(result.stdout).unwrap();
        assert_eq!(out.matches("first").count(), 2, "{out}");
        assert!(!out.contains("second") && !out.contains("third"), "{out}");
    }
}

#[test]
fn issue_report_changes_only_arguments() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("report.rush"), report()).unwrap();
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
                && text.ends_with(&format!("{name}\n")),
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
        let result = run(
            dir,
            &format!(
                "{capture}\npin-from out r.stdout\npin-from err r.stderr\ncat @file:out > out\ncat @file:err > err\nexit $r.status"
            ),
            &[],
        );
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
fn stage_order_and_reason_are_independent_of_pipeline_status() {
    let tmp = tempdir().unwrap();
    let result = run(
        tmp.path(),
        r#"let r = false | cat
flow
for code in r.statuses {
    printf 'status=%s\n' $code
}
printf 'final=%s\n' $r.status
let job = spawn sh -c 'sleep 0.2; exit 7' | sh -c 'exit 143'
flow
let x = await job
flow 5
for s in x.stages {
    printf 'stage=%s:%s\n' $s.status $s.signal
}
let y = sh -c 'kill -TERM $$' | cat
flow
for s in y.stages {
    printf 'stage=%s:%s\n' $s.status $s.signal
}
yes | head -n 1 && echo ok || echo wrong
flow
"#,
        &[],
    );
    let text = String::from_utf8_lossy(&result.stdout);
    for part in [
        "[exit 1]",
        "[exit 0]",
        "status=1\nstatus=0\nfinal=0",
        "[未回収]",
        "[exit 7]",
        "stage=7:null\nstage=143:null",
        "[signal 15]",
        "stage=143:15\nstage=0:null",
        "y\nok\n",
    ] {
        assert!(text.contains(part), "{part}: {text} {:?}", result.stderr);
    }
    assert!(result.status.success() && !text.contains("wrong"));
}

#[test]
fn nul_paths_preserve_git_order_and_never_substitute_invalid_names() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let git = |args: &[&str]| {
        let r = Command::new("/usr/bin/git")
            .env_clear()
            .env("HOME", dir)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(r.status.success(), "{r:?}");
        r.stdout
    };
    git(&["init", "-q"]);
    let names = ["-e", "a b", "c\nd", "@absent", "*", "猫"];
    for name in names {
        fs::write(dir.join(name), b"").unwrap();
    }
    let mut add = vec!["--literal-pathspecs", "add", "--"];
    add.extend(names);
    git(&add);
    let raw = git(&["ls-files", "-z"]);
    assert_eq!(raw.iter().filter(|&&b| b == 0).count(), names.len());
    let result = run(
        dir,
        r"let r = git ls-files -z
for path in r.paths0() {
    printf '%s\0' $path
}
for empty in (printf '').paths0() {
    echo wrong
}",
        &[],
    );
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, raw);
    let data = b"valid\0\xff\0";
    fs::write(dir.join("list"), data).unwrap();
    let r = run(dir, "for p in (cat list).paths0() {\n    echo $p\n}", &[]);
    assert!(
        !r.status.success()
            && r.stdout.is_empty()
            && String::from_utf8_lossy(&r.stderr).contains("UTF-8")
    );
    assert_eq!(run(dir, "cat list | cat", &[]).stdout, data);
}

#[test]
fn pin_limits_preserve_existing_bytes() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let mut source = String::from("let r = printf original\n");
    for i in 0..16 {
        source += &format!("pin-from p{i} r.stdout\n");
    }
    source += "pin-from extra r.stdout || echo full\nlet big = head -c 4194305 /dev/zero\npin-from p0 big.stdout || echo large\npin-from p0 r.status || echo wrong\ncat @file:p0 @file:p15";
    let result = run(dir, &source, &[]);
    assert!(
        result.status.success()
            && result
                .stdout
                .ends_with(b"full\nlarge\nwrong\noriginaloriginal"),
        "{result:?}"
    );
}

#[test]
fn unquoted_home_is_one_argument_and_mv_uses_the_directory() {
    let tmp = tempdir().unwrap();
    let work = tmp.path().join("work");
    let home = tmp.path().join("home [ab] ?");
    fs::create_dir(&work).unwrap();
    fs::create_dir(&home).unwrap();
    fs::write(work.join("sample"), "ok").unwrap();
    fs::write(
        work.join("home.rush"),
        r#"let value = '~/from_variable'
printf '<%s>\n' ~ ~/file '~' "~" \~ \~/file ~other a/~ $value
for item in argv {
    printf '<%s>\n' $item
}
mv sample ~
printf 'saved\n' > ~/note.txt
cat < ~/note.txt
printf '<%s>\n' ~/'my notes'
printf '<%s>\n' ~/*.txt
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rush"))
        .current_dir(&work)
        .env("HOME", &home)
        .args(["home.rush", "~", "~/arg"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(result.stderr.is_empty(), "{result:?}");
    let h = home.display();
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        format!(
            "<{h}>\n<{h}/file>\n<~>\n<~>\n<~>\n<~/file>\n<~other>\n<a/~>\n<~/from_variable>\n<~>\n<~/arg>\nsaved\n<{h}/my notes>\n<{h}/note.txt>\n"
        )
    );
    assert_eq!(fs::read(home.join("sample")).unwrap(), b"ok");
    assert!(!work.join("sample").exists());
    assert!(!work.join("~").exists());
}

#[test]
fn a_missing_home_stops_the_command_but_not_a_skipped_branch() {
    let tmp = tempdir().unwrap();
    fs::write(tmp.path().join("sample"), "kept").unwrap();
    let result = run(
        tmp.path(),
        "unset HOME\ntrue || echo ~\nprintf ready\nmv sample ~",
        &[],
    );
    assert_eq!(result.stdout, b"ready", "{result:?}");
    assert!(!result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("HOME"));
    assert!(tmp.path().join("sample").exists());
    assert!(!tmp.path().join("~").exists());
}

#[test]
fn relative_home_follows_cd_and_stays_literal_in_patterns() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let home = "home [ab] ? *";
    for work in ["first", "second"] {
        fs::create_dir_all(dir.join(work).join(home)).unwrap();
        fs::write(dir.join(work).join("sample"), work).unwrap();
    }
    let decoy = dir.join("second/home [ab] x *");
    fs::create_dir(&decoy).unwrap();
    fs::write(decoy.join("decoy.txt"), "").unwrap();
    let result = run(
        dir,
        r"export HOME 'home [ab] ? *'
cd first
pwd
printf '%s\n' ~
mv sample ~
cd ../second
pwd
printf '%s\n' ~ ~/new
mv sample ~/new
printf 'saved\n' > ~/note.txt
cat < ~/note.txt
printf '%s\n' ~/*.txt
",
        &[],
    );
    assert!(result.status.success(), "{result:?}");
    let out = String::from_utf8(result.stdout).unwrap();
    let lines: Vec<_> = out.lines().collect();
    let (first, second) = (lines[0], lines[2]);
    assert!(
        first.ends_with("/first") && second.ends_with("/second"),
        "{out}"
    );
    let (a, b) = (format!("{first}/{home}"), format!("{second}/{home}"));
    let (new, note) = (format!("{b}/new"), format!("{b}/note.txt"));
    assert_eq!(lines, [first, &a, second, &b, &new, "saved", &note]);
    for (work, file) in [("first", "sample"), ("second", "new")] {
        let moved = dir.join(work).join(home).join(file);
        assert_eq!(fs::read_to_string(moved).unwrap(), work);
        assert!(!dir.join(work).join("sample").exists());
    }
}

#[test]
fn invalid_home_fails_before_launch_without_changing_files() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("sample"), "source").unwrap();
    fs::write(dir.join("regular"), "sentinel").unwrap();
    let homes = [
        None,
        Some(std::path::PathBuf::new()),
        Some("missing".into()),
        Some(dir.join("absent")),
        Some("regular".into()),
        Some(dir.join("regular")),
    ];
    for home in homes {
        for source in [
            "mv sample ~",
            "sh -c 'printf launched > marker' sh ~/new",
            "printf clobber > ~",
        ] {
            fs::write(dir.join("home.rush"), source).unwrap();
            let mut command = Command::new(env!("CARGO_BIN_EXE_rush"));
            command.current_dir(dir).arg("home.rush");
            match &home {
                Some(home) => command.env("HOME", home),
                None => command.env_remove("HOME"),
            };
            let result = command.output().unwrap();
            assert!(!result.status.success(), "{home:?} {source}: {result:?}");
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("HOME"),
                "{home:?} {source}: {result:?}"
            );
            for (file, data) in [("sample", "source"), ("regular", "sentinel")] {
                assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), data);
            }
            for file in ["marker", "missing", "absent", "~"] {
                assert!(!dir.join(file).exists(), "{home:?} {source}: {file}");
            }
        }
    }
}

#[test]
fn invalid_home_does_not_affect_literals_or_skipped_commands() {
    let tmp = tempdir().unwrap();
    let result = run(
        tmp.path(),
        r#"export HOME missing
let value = '~/variable'
true || echo ~
false && echo ~ || printf 'skipped\n'
printf '%s\n' '~' "~" \~ \~/file ~other ~other/path a/~ $value
for item in argv {
    printf '%s\n' $item
}
"#,
        &["~", "~/arg"],
    );
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        result.stdout,
        b"skipped\n~\n~\n~\n~/file\n~other\n~other/path\na/~\n~/variable\n~\n~/arg\n",
        "{result:?}"
    );
}
