use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use tempfile::tempdir;

fn run(dir: &Path, check: bool) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rush"))
        .args(check.then_some("--check"))
        .arg("test.rush")
        .current_dir(dir)
        .env("HOME", dir)
        .env("PATH", ".:/usr/bin:/bin")
        .output()
        .unwrap()
}

#[test]
fn invalid_variable_comparisons_never_run_or_redirect() {
    for (value, condition) in [
        ("1", "1!=0"),
        ("1", "1!= 0"),
        ("1", "1 !=0"),
        ("1", "n!=0"),
        ("1", "n!= 0"),
        ("1", "n !=0"),
        ("1", "n==0"),
        ("1", "n ==0"),
        ("1", "1>existing"),
        ("1", "-1 < existing"),
        ("1", "'pwd' > existing"),
        ("1", "'a b'>existing"),
        ("1", r#""a\" b" > existing"#),
        ("1", r#""a\" b">0"#),
        ("1", r#""a\" b" < existing"#),
        ("1", r#""a\" >> b" > existing"#),
        ("1", r#""a\" | b" > existing"#),
        ("1", r#""a\" = b" > existing"#),
        ("1", r#""a\" b"\t > existing"#),
        ("1", r#""a"" b" > existing"#),
        ("1", r#""a"\ b > existing"#),
        ("1", r#"'a'" b" > existing"#),
        ("1", r#""a\\" > existing"#),
        ("1", r#""a\\\" b" > existing"#),
        ("1", "\"あ\\\"\t終\"\t>existing"),
        ("1", "n>existing"),
        ("1", "(true).status > existing"),
        ("1", "(true).status>existing"),
        ("1", "(printf x).text() > existing"),
        ("1", "(printf 'a > b').text() != 'x'"),
        ("1", "result.status>existing"),
        ("false", "n.status > existing"),
        ("'pwd'", "$n > existing"),
        ("'./probe'", "$n > existing"),
        ("'./probe'", "$n<existing"),
        ("'./probe'", "$n >="),
        ("'./probe'", "$n < existing"),
        ("'./probe'", "$n\t>=\t> 0"),
        ("'./probe'", "$n <= > 0"),
        ("'./probe'", "$n>0"),
        ("'./probe'", "$n >0"),
        ("'./probe'", "$n< 0"),
        ("'./probe'", "$n = 0"),
        ("'./probe'", "$n ==0"),
        ("'./probe'", "$n!=0"),
        ("'./probe'", "$n.trim() > existing"),
        (r#"(printf '{"x!":"./probe"}').json()"#, "$n.x! > existing"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("probe"), "#!/bin/sh\necho ran > invoked\n").unwrap();
        fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
        for name in [
            "1",
            "-1",
            "n",
            "(true).status",
            "(printf",
            "result.status",
            "n.status",
            "pwd",
            "a b",
            "a\" b",
            "a\" >> b",
            "a\" | b",
            "a\" = b",
            "a\" bt",
            "a\\",
            "a\\\" b",
            "あ\"\t終",
            "1!=0",
            "1!=",
            "n!=0",
            "n!=",
            "n==0",
        ] {
            std::os::unix::fs::symlink("probe", dir.join(name)).unwrap();
        }
        fs::write(dir.join("existing"), "keep").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("let n = {value}\nprintf ran > earlier\nif {condition} {{\n}}\n"),
        )
        .unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(2), "{condition}: {out:?}");
            assert!(err.contains("3 行目"), "{condition}: {out:?}");
            for path in ["earlier", "invoked", "0", "=", "=0"] {
                assert!(!dir.join(path).exists(), "{condition} created {path}");
            }
            assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep");
        }
    }
}

#[test]
fn escaped_quotes_keep_comparison_operators_inside_command_paths() {
    for op in ["==", "!="] {
        let path = format!(r#"./case" {op} x/probe"#);
        for cmd in [format!("'{path}'"), format!(r#""./case\" {op} x/probe""#)] {
            for (suffix, stdout, log) in
                [("", "outputhit", "keep"), (" >> log", "hit", "keepoutput")]
            {
                let tmp = tempdir().unwrap();
                let dir = tmp.path();
                let probe = dir.join(&path);
                fs::create_dir(probe.parent().unwrap()).unwrap();
                fs::write(&probe, "#!/bin/sh\nprintf ran >> invoked\nprintf output\n").unwrap();
                fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
                fs::write(dir.join("log"), "keep").unwrap();
                let script = format!("if {cmd}{suffix} {{\nprintf hit\n}}\n");
                fs::write(dir.join("test.rush"), &script).unwrap();

                let checked = run(dir, true);
                assert!(checked.status.success(), "{script}: {checked:?}");
                assert!(!dir.join("invoked").exists(), "{script}");
                assert_eq!(fs::read(dir.join("log")).unwrap(), b"keep", "{script}");

                let out = run(dir, false);
                assert!(out.status.success(), "{script}: {out:?}");
                assert_eq!(out.stdout, stdout.as_bytes(), "{script}");
                assert_eq!(fs::read(dir.join("invoked")).unwrap(), b"ran", "{script}");
                assert_eq!(
                    fs::read(dir.join("log")).unwrap(),
                    log.as_bytes(),
                    "{script}"
                );
            }
        }
    }
}

#[test]
fn command_escapes_and_literal_comparison_backslashes_are_distinct() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    // Keep the unusual command name without changing argv[0] for a multicall printf.
    let probe = dir.join("a\" b");
    fs::write(&probe, "#!/bin/sh\nexec /usr/bin/printf \"$@\"\n").unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
    let script = r#"if "end\" == 'end\' {
    printf literal
}
if ./"a\" b" 'ok' o> existing {
    printf path
}
if printf '%s' "a\" b" {
    printf done
}
let saved = (printf x).text()
if saved == 'x' {
    printf saved
}
"#;
    fs::write(dir.join("test.rush"), script).unwrap();
    let checked = run(dir, true);
    assert!(checked.status.success(), "{checked:?}");
    assert!(!dir.join("existing").exists());
    let out = run(dir, false);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, b"literalpatha\" bdonesaved");
    assert_eq!(fs::read(dir.join("existing")).unwrap(), b"ok");

    // An unclosed command word is not a typed string ending in a backslash.
    assert_rejected_before_writes(
        r#"if "a\" b > existing {
}"#,
    );
}

#[test]
fn numeric_syntax_cannot_select_a_command_or_truncate_a_file() {
    for name in [
        "1.5", "1e3", "-.5", "+3.0E-2", "1.", ".25e+3", "1e9999", "1_000", "0x10", "-0b10", "0o77",
        "7z", "1example", "./1.5",
    ] {
        let explicit = matches!(name, "7z" | "1example" | "./1.5");
        for (op, existing) in [(" > ", true), (">", false), (" <= ", true), ("!=", false)] {
            if explicit && op != " > " {
                continue;
            }
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            fs::write(
                dir.join("probe"),
                "#!/bin/sh\nprintf called > invoked\nprintf output\n",
            )
            .unwrap();
            fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
            std::os::unix::fs::symlink("probe", dir.join(name)).unwrap();
            let op = if explicit { " o> " } else { op };
            if op == "!=" {
                std::os::unix::fs::symlink("probe", dir.join(format!("{name}!=0"))).unwrap();
            }
            if existing {
                fs::write(dir.join("0"), "keep").unwrap();
            }
            let source = format!(
                "printf before > earlier\nif {name}{op}0 {{\nprintf hit\n}}\nprintf after > later\n"
            );
            fs::write(dir.join("test.rush"), &source).unwrap();
            for check in [true, false] {
                let out = run(dir, check);
                let label = format!("{source} check={check}: {out:?}");
                assert_eq!(
                    out.status.code(),
                    Some(if explicit { 0 } else { 2 }),
                    "{label}"
                );
                let ran = explicit && !check;
                for marker in ["invoked", "earlier", "later"] {
                    assert_eq!(dir.join(marker).exists(), ran, "{label}");
                }
                if !check || !explicit {
                    assert_eq!(
                        out.stdout,
                        if ran { "hit" } else { "" }.as_bytes(),
                        "{label}"
                    );
                }
                if !explicit {
                    assert!(
                        String::from_utf8_lossy(&out.stderr).contains("2 行目"),
                        "{label}"
                    );
                }
                if ran || existing {
                    assert_eq!(
                        fs::read_to_string(dir.join("0")).unwrap(),
                        if ran { "output" } else { "keep" },
                        "{label}"
                    );
                } else {
                    assert!(!dir.join("0").exists(), "{label}");
                }
            }
        }
    }
}

#[test]
fn malformed_nested_conditions_are_rejected_before_execution() {
    for source in [
        "let result = false\nif result.status > existing {\n}",
        "let n = 1\nif true {\n} else {\nif n > existing {\n}\n}",
        "fn inspect n {\nif n > existing {\n}\n}\ninspect 1",
        "for n in argv {\nif n > existing {\n}\n}",
    ] {
        assert_rejected_before_writes(source);
    }
}

#[test]
fn function_conditions_consider_later_bindings_before_any_side_effect() {
    for (test, binding, rejected) in [
        ("n > 0", "let n = 1", false),
        ("n>existing", "let n = 1", true),
        ("n!=0", "let n = 1", true),
        ("n < existing", "let n = 1", true),
        ("n == 1", "let n = 1", false),
        ("n != 0", "let n = 1", false),
        ("n o> existing", "let other = 1", false),
        ("./n o> existing", "let n = 1", false),
    ] {
        let temp = tempdir().unwrap();
        let dir = temp.path();
        fs::write(dir.join("existing"), "keep").unwrap();
        fs::write(
            dir.join("n"),
            "#!/bin/sh\nprintf called > invoked\nprintf output\n",
        )
        .unwrap();
        fs::set_permissions(dir.join("n"), fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink("n", dir.join("n!=0")).unwrap();
        let source = format!(
            "printf before > earlier\nfn f {{\n    if {test} {{\n        printf hit\n    }}\n}}\n{binding}\nf\nprintf after > later\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            let label = format!("{source} check={check}: {out:?}");
            assert_eq!(
                out.status.code(),
                Some(if rejected { 2 } else { 0 }),
                "{label}"
            );
            let ran = !check && !rejected;
            let command = ran && test.contains("o>");
            assert_eq!(dir.join("invoked").exists(), command, "{label}");
            assert_eq!(dir.join("earlier").exists(), ran, "{label}");
            assert_eq!(dir.join("later").exists(), ran, "{label}");
            assert!(!dir.join("0").exists(), "{label}");
            assert_eq!(
                fs::read_to_string(dir.join("existing")).unwrap(),
                if command { "output" } else { "keep" },
                "{label}"
            );
            if ran {
                assert_eq!(out.stdout, b"hit", "{label}");
            }
            if rejected {
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains("3 行目"),
                    "{label}"
                );
            }
        }
    }
}

fn assert_rejected_before_writes(source: &str) {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("existing"), "keep").unwrap();
    fs::write(dir.join("n"), "#!/bin/sh\nprintf called > invoked\n").unwrap();
    fs::set_permissions(dir.join("n"), fs::Permissions::from_mode(0o700)).unwrap();
    for name in [
        "n!=0",
        "n==0",
        "9223372036854775808",
        "-9223372036854775809",
        "1-typo-2+3",
        "1-2-typo",
        "7-zip",
        "[",
        "1-n-typo",
        "n-1-typo",
        "1-typo",
        "1-typo*2",
        "1-max",
    ] {
        std::os::unix::fs::symlink("n", dir.join(name)).unwrap();
    }
    fs::write(
        dir.join("test.rush"),
        format!("printf before > earlier\n{source}\nprintf after > later\n"),
    )
    .unwrap();
    for check in [true, false] {
        let out = run(dir, check);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{source}, check={check}: {out:?}"
        );
        assert!(
            out.stdout.is_empty() && !out.stderr.is_empty(),
            "{source}: {out:?}"
        );
        for marker in ["earlier", "later", "invoked", "0", "9", "log", "inside"] {
            assert!(!dir.join(marker).exists(), "{source} created {marker}");
        }
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep");
    }
}

#[test]
fn caller_bindings_are_considered_before_running_the_script() {
    for caller in [
        "fn g n {\nf\n}\ng 1",
        "fn g {\nlet n = 1\nf\n}\ng",
        "fn g n {\nlet r = f\n}\ng 1",
        "fn g n {\nh\n}\nfn h {\nf | cat\n}\ng 1",
        "if true {\nlet n = 1\nf\n}",
        "for n in (printf 1).lines() {\nf\n}",
        "for n in stream lines printf 1 {\nf\n}",
    ] {
        for condition in ["n x o> existing", "n>existing", "n!=0"] {
            assert_rejected_before_writes(&format!(
                "fn f {{\nif {condition} {{\nprintf ran > inside\n}}\n}}\n{caller}"
            ));
        }
    }
}

#[test]
fn malformed_comparisons_are_syntax_errors_even_in_unvisited_blocks() {
    for test in [
        "n!=0",
        "n==0",
        "n !=0",
        "n ==0",
        "9223372036854775808 > 0",
        "-9223372036854775809<existing",
    ] {
        assert_rejected_before_writes(&format!("if {test} {{\n}}"));
    }
    for test in [
        "$n == 1 > 0",
        "$n != 1 > existing",
        "$n == 1>0",
        "$n != 1<existing",
        "$n ==",
        "$n !=",
        "$n == 1 == 2",
        "$n == 'x' | cat",
        "1>existing == 0",
        "$n == $other.field>existing",
        "$n == 'not closed",
        "$n == 1!=0",
        "$n == $",
    ] {
        assert_rejected_before_writes(&format!("let n = 1\nif {test} {{\n}}"));
        assert_rejected_before_writes(&format!("if false {{\nif {test} {{\n}}\n}}"));
    }
}

#[test]
fn every_command_position_is_checked_before_any_side_effect() {
    let prefix = "fn show x {\nprintf '%s' $x\n}\nlet n = './n'\n";
    for value in [
        "$n",
        "n",
        "1.5",
        "'a b'",
        "\"a\\\" b\"",
        "(true).status",
        "result.status",
    ] {
        for before in [
            "true && ",
            "false || ",
            "true&&",
            "true | ",
            "true && false || ",
            "true 2>&1 && ",
            "printf '&& x' o> /dev/null && ",
            // Typed arguments end at the quote, even after a backslash.
            "show \"end\\\" && ",
            "! ",
            "not ",
            "true && ! ",
        ] {
            for op in [" > existing", ">0", " < existing", " == 1", " != 1", "!=1"] {
                assert_rejected_before_writes(&format!("{prefix}if {before}{value}{op} {{\n}}"));
            }
        }
    }
    for test in [
        "$n + 1 > existing",
        "1 + > 0",
        "$n +1 > existing",
        "$n+ 1 > existing",
        "$n -1 > existing",
        "n + m > existing",
        "n ** m > existing",
        "$n+$m > existing",
        "$n +$m > existing",
        "$n * -$m > existing",
        "$n.x+m > existing",
        "n * (m + 1) > existing",
        "n[0] > existing",
        "len(n) > existing",
        "len($n, 1) > existing",
        "@n > existing",
        "n and m > existing",
        "$n or $m > existing",
        "not n+m > existing",
        "! pwd > existing",
        "true && n+m > existing",
        "true | $n +1 > existing",
        "1+1 > 0",
        "n - 1 < existing",
        "!$n > 0",
        "-$n > existing",
        "+n>0",
    ] {
        assert_rejected_before_writes(&format!("{prefix}if {test} {{\n}}"));
        assert_rejected_before_writes(&format!("{prefix}fn f {{\nif true && {test} {{\n}}\n}}"));
    }
}

#[test]
fn standalone_greater_than_never_redirects_a_condition_command() {
    for test in [
        "1-typo-2+3 > existing",
        "1-2-typo 2>&1 > existing",
        "1-2-typo o> log > existing",
        "1-2-typo o>o>existing",
        "1-2-typo 2>2>existing",
        "1-2-typo <<< $n > existing",
        "1-typo-2+3 > 0",
        "7-zip * > existing",
        "printf x o> log | cat > existing",
        "printf x o> log && cat > existing",
        "printf x o> log || cat > existing",
        "1-2-typo 2>log > existing",
        "1-2-typo 2>>log > existing",
        "1-2-typo >> log > existing",
        "1-2-typo x 2>&1 > existing",
        "1-typo > existing",
        "7-zip -2 > existing",
        "./n > existing",
        "./n>existing",
        "./n > 0",
        "[ $n > 9 ]",
    ] {
        for prefix in ["", "true && ", "false || ", "true | "] {
            assert_rejected_before_writes(&format!(
                "let n = 10\nif {prefix}{test} {{\nprintf ran > inside\n}}"
            ));
        }
    }
}

#[test]
fn joined_words_and_flags_are_command_syntax() {
    for test in [
        "1-typo",
        "n-m",
        "1-2-typo 2>&1",
        "1-typo-2+3",
        "7-zip -2",
        "7-zip *",
        "./n x",
        "./n -x",
        "./n --long",
        "./n --k=v",
        "./n a=b",
        "./n -",
        "./n - file",
        "./n '-1'",
        "./n x +1",
        "./n ./m",
        "./n /etc",
        "./n +1",
        "./n -m",
        "probe +1",
        "probe n+m",
        "my-tool",
        "7-zip",
        "g++",
        "probe 'len(n)'",
    ] {
        for redirect in ["", " o> existing", " < existing"] {
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            fs::write(dir.join("existing"), "keep").unwrap();
            fs::write(
                dir.join("probe"),
                "#!/bin/sh\nprintf called > invoked\nprintf output\n",
            )
            .unwrap();
            fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
            let head = test.split_whitespace().next().unwrap();
            if head != "probe" {
                std::os::unix::fs::symlink("probe", dir.join(head)).unwrap();
            }
            let source = format!("let n = 1\nlet m = 2\nif {test}{redirect} {{\nprintf hit\n}}\n");
            fs::write(dir.join("test.rush"), &source).unwrap();
            for check in [true, false] {
                let out = run(dir, check);
                let label = format!("{source} check={check}: {out:?}");
                if redirect == " < existing" {
                    assert_eq!(out.status.code(), Some(2), "{label}");
                    assert!(!dir.join("invoked").exists(), "{label}");
                    assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep");
                    continue;
                }
                assert!(out.status.success(), "{label}");
                assert_eq!(dir.join("invoked").exists(), !check, "{label}");
                let written = !check && redirect.contains("o>");
                assert_eq!(
                    fs::read_to_string(dir.join("existing")).unwrap(),
                    if written { "output" } else { "keep" },
                    "{label}"
                );
                if !check {
                    assert_eq!(
                        out.stdout,
                        if written { &b"hit"[..] } else { b"outputhit" },
                        "{label}"
                    );
                }
            }
        }
    }
}

#[test]
fn stderr_redirects_and_explicit_paths_are_not_arithmetic() {
    for test in [
        "$n + 2>existing",
        "$n - 2>existing",
        "n + 1 - 2>existing",
        "true | $n + 2>existing",
        "$n + 2>=1",
        "$n +2>existing",
        "2>existing",
        "n+'a-b' > existing",
    ] {
        assert_rejected_before_writes(&format!("let n = './n'\nif {test} {{\n}}"));
    }
    for (test, written) in [
        ("./n 2>>existing", "keeperror"),
        ("./n x 2>>existing", "keeperror"),
        ("./n -1 2>>existing", "keeperror"),
        ("./n '+' 2>>existing", "keeperror"),
        ("./n + 2>>existing", "keeperror"),
        ("./'(tool)' o> existing", "output"),
        ("./\"(tool)\" o> existing", "output"),
        (r"./\(tool\) o> existing", "output"),
        ("./(tool) x o> existing", "output"),
        ("bin/'[tool]' o> existing", "output"),
        ("./n+m o> existing", "output"),
        ("./'a+b' o> existing", "output"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir(dir.join("bin")).unwrap();
        fs::write(dir.join("existing"), "keep").unwrap();
        for name in ["n", "(tool)", "bin/[tool]", "n+m", "a+b"] {
            fs::write(
                dir.join(name),
                "#!/bin/sh\nprintf output\nprintf error >&2\n",
            )
            .unwrap();
            fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(
            dir.join("test.rush"),
            format!("let n = './n'\nif {test} {{\n}}\n"),
        )
        .unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{test}: {checked:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep", "{test}");
        let out = run(dir, false);
        assert!(out.status.success(), "{test}: {out:?}");
        assert_eq!(
            fs::read_to_string(dir.join("existing")).unwrap(),
            written,
            "{test}"
        );
    }
}

#[test]
fn spaced_signs_and_attached_equals_are_not_command_arguments() {
    for test in [
        "$n + - 1 > existing",
        "$n + - 2>existing",
        "$n - - 1 > existing",
        "$n * + - $n > existing",
        "- $n > existing",
        "+ n > existing",
        "n and not n > existing",
        "$n + 1=0",
        "$n +1=0",
        "$n -1=0",
        "$n + n=0",
        "$n + $n=0",
        "$n + - 1=0",
        "$n +1+n=0",
        "n + 1=0",
        "true && $n + 1=0",
        "$n and n=0",
        "$n += 1",
        "$n + 1=0 > existing",
        "$n + len(n)=0",
        "$n.status/2 > existing",
        "n/(n+1) > existing",
    ] {
        assert_rejected_before_writes(&format!("let n = './n'\nif {test} {{\n}}"));
    }
    for test in [
        "tools.v1/n",
        "tools.v1/n x",
        "tools.v1/'(tool)'",
        "tools.v1/a+b",
        "'my dir'/n",
        r"my\ dir/n",
        "./n a=b",
        "./n 1=0",
        "./n -k=v",
        "./n --k=v",
        "./n --n=0",
        "./n --n",
        "./n x + 1=0",
        "./n - a=b",
        "./n - 1 a=b",
        "./n /etc.conf",
        "./n '+' 1=0",
        "./n + - 1",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        for name in [
            "n",
            "tools.v1/n",
            "tools.v1/(tool)",
            "tools.v1/a+b",
            "my dir/n",
        ] {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "#!/bin/sh\nprintf output\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(dir.join("existing"), "keep").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("let n = './n'\nif {test} o> existing {{\n}}\n"),
        )
        .unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{test}: {checked:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep", "{test}");
        let out = run(dir, false);
        assert!(out.status.success(), "{test}: {out:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"output", "{test}");
    }
}

#[test]
fn division_is_distinct_from_path_arguments() {
    for test in [
        "$n + 6 /2+1 > existing",
        "$n + 6 /2+1=0",
        "$n /2-1 > existing",
        "$n /2*n > existing",
        "$n /2/3 > existing",
        "$n + 6 /2+$n > existing",
        "$n /n.x+1 > existing",
        "$n + 6 /2+ 1 > existing",
        "n.x /1_000- 1 > existing",
        "true && 1 /6**1> 0",
    ] {
        assert_rejected_before_writes(&format!("let n = './n'\nif {test} {{\n}}"));
    }
    // Only spaced operators form arithmetic. A malformed comparison must
    // not fall back to a command, even when the operator resembles a path.
    for operator in ["+", "-", "*", "/", "%"] {
        for test in [
            format!("$n {operator} > 0"),
            format!("$n {operator} 6 > existing"),
            format!("$n {operator} 6 {operator} == 0"),
            format!("$n {operator} 6 == 0 > existing"),
        ] {
            assert_rejected_before_writes(&format!("let n = 1\nif {test} {{\n}}"));
        }
    }
    for test in [
        "./probe /etc.conf",
        "./probe /2024/a.txt",
        "./probe /2/a-1",
        "./probe /n.d/x.sh",
        "./probe /a+b",
        "./probe -- 1",
        "./probe -- -1",
        "2024/12-a.sh x",
        "2024/run.sh",
        "2024/12/run.sh",
        "2024/12-a/run.sh x",
        "./1-2-run",
        "7-run",
        "7-run -x",
        "7-run --n",
        "7-run /2/x",
        "2024/a-1/run.sh -1",
        "n/run.sh + 1",
        "n.d/run.sh /2+1",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        for name in [
            "probe",
            "2024/12-a.sh",
            "2024/run.sh",
            "2024/12/run.sh",
            "2024/12-a/run.sh",
            "1-2-run",
            "7-run",
            "2024/a-1/run.sh",
            "n/run.sh",
            "n.d/run.sh",
        ] {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "#!/bin/sh\nprintf output\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(dir.join("existing"), "keep").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("let n = './probe'\nif {test} o> existing {{\n}}\n"),
        )
        .unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{test}: {checked:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep", "{test}");
        let out = run(dir, false);
        assert!(out.status.success(), "{test}: {out:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"output", "{test}");
    }
}

#[test]
fn unfinished_expressions_are_distinct_from_single_arguments() {
    for value in ["$n", "n", "1", "$n + 1", "true && $n", "true | $n"] {
        for operator in [
            "++", "+", "- -", "+ -", "%", "**", "^", "and", "or", "mod", "!",
        ] {
            for op in [" > existing", " == 0"] {
                assert_rejected_before_writes(&format!(
                    "let n = 1\nif {value} {operator}{op} {{\n}}"
                ));
            }
        }
    }
    for test in [
        "$n + 1 - > existing",
        "$n + 1 / > existing",
        "$n + 1 * > existing",
        "$n+1 - > existing",
        "1 - > existing",
        "- $n - > existing",
        "n! > existing",
        "5!>existing",
        "$n ~= 0",
        "$n := 0",
        "$n (1) > existing",
        "$n + ( 1 + 2 ) > existing",
        "+ > existing",
        "> existing",
        "< existing",
        ">> existing",
        "true && > existing",
        "false || < existing",
    ] {
        assert_rejected_before_writes(&format!("let n = './n'\nif {test} {{\n}}"));
    }
    for test in [
        "./n -",
        "./n /",
        "./n *",
        "./n ?",
        "./n ~",
        "./n .",
        "./n --",
        "./n - x",
        "./n x +",
        "./n x ++",
        "./n '+'",
        "./n '++'",
        "./n ! -name x",
        "./n a,b",
        "./n a:b",
        "./n ++",
        "./n + 1 +",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("n"), "#!/bin/sh\ncat\n").unwrap();
        fs::set_permissions(dir.join("n"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("input"), "input").unwrap();
        fs::write(dir.join("existing"), "keep").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("let n = './n'\nif cat input | {test} o> existing {{\n}}\n"),
        )
        .unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{test}: {checked:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep", "{test}");
        let out = run(dir, false);
        assert!(out.status.success(), "{test}: {out:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"input", "{test}");
    }
}

#[test]
fn malformed_operands_and_literal_command_arguments_are_distinct() {
    for value in ["$n", "n", "1", "$n + 1", "true && $n"] {
        for operand in [
            "+( 1 + 2 )",
            "+max(1, 2)",
            "-( 1 + 2 )",
            "*max( 1, 2 )",
            "/( 1 + 2 )",
            "%max(1, 2)",
            "+2*max(1, 2)",
            "--max(1, 2)",
            "+n[ 0 ]",
            "+ max (1, 2)",
            "- max (1, 2)",
            "+ typo",
            "+ typo.x/2",
            "+ typo+1",
            "and typo",
            "+ -typo",
        ] {
            for op in [" > existing", " == 0", " != 0"] {
                assert_rejected_before_writes(&format!(
                    "let n = './n'\nif {value} {operand}{op} {{\n}}"
                ));
            }
        }
    }
    for test in ["not typo > existing", "- typo > existing", "1 - typo > 0"] {
        assert_rejected_before_writes(&format!("let n = './n'\nif {test} {{\n}}"));
    }
    for test in [
        "./n +%Y-%m-%d",
        "./n +typo",
        "./n -typo",
        "./n - typo",
        "./n / typo",
        "./n x ( 1 )",
        r"./n \( -name x \)",
        "./n '+' typo",
        "./n + ./file",
        "./n + /etc/hosts",
        "./n +( 1 )",
        "./n +max(1, 2) a=b",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("n"), "#!/bin/sh\nprintf output\n").unwrap();
        fs::set_permissions(dir.join("n"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("existing"), "keep").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("let n = './n'\nif {test} o> existing {{\n}}\n"),
        )
        .unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{test}: {checked:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep", "{test}");
        let out = run(dir, false);
        assert!(out.status.success(), "{test}: {out:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"output", "{test}");
    }
}

#[test]
fn long_conditions_are_diagnosed_without_exhausting_the_stack() {
    let long = |first: &str, next: &str| format!("{first}{}", next.repeat(100_000));
    for test in [
        long("1", "+1") + " > existing",
        long("n", "-n") + ">existing",
        long("$n", "+$n") + " > existing",
        long("1e-1", "-1e-1") + " > existing",
        long("1", " + 1") + " > existing",
        long("1", " + 1") + " + 2>existing",
        long("1", "+") + "1 > existing",
        long("", "not ") + "n > existing",
        long("$n +", " -") + " 1 > existing",
        long("", "(") + " > existing",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("existing"), "keep").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("let n = 1\nprintf ran > earlier\nif {test} {{\n}}\n"),
        )
        .unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            let label = &test[..12];
            assert_eq!(out.status.code(), Some(2), "{label}: {:?}", out.status);
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("3 行目"),
                "{label}"
            );
            assert!(!dir.join("earlier").exists(), "{label}");
            assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep", "{label}");
        }
    }
}

#[test]
fn valid_command_lists_in_conditions_still_run() {
    for (test, written) in [
        ("true && printf ok o> out", "ok"),
        ("false || printf ok o> out", "ok"),
        ("printf ok | cat o> out && true", "ok"),
        ("true && printf ok 2>&1 | cat o> out", "ok"),
        ("printf '&& $n > x' o> out", "&& $n > x"),
        (r#"printf "a\" && $n > b" o> out"#, "a\" && $n > b"),
        ("true && printf %s $n o> out", "printf"),
        ("true && env $n ok o> out", "ok"),
        ("true && printf ok >> out", "ok"),
        ("true && ./n o> out", "path"),
        ("cat input o> out", "input"),
        ("cat input | cat - o> out", "input"),
        (r#"show "end\" o> out && true"#, "end\\"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("input"), "input").unwrap();
        fs::write(dir.join("n"), "#!/bin/sh\nprintf path\n").unwrap();
        fs::set_permissions(dir.join("n"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("fn show x {{\nprintf %s $x\n}}\nlet n = 'printf'\nif {test} {{\n}}\n"),
        )
        .unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{test}: {checked:?}");
        assert!(!dir.join("out").exists());
        let out = run(dir, false);
        assert!(out.status.success(), "{test}: {out:?}");
        assert_eq!(
            fs::read_to_string(dir.join("out")).unwrap(),
            written,
            "{test}"
        );
    }
}

#[test]
fn valid_dynamic_comparisons_and_explicit_commands_still_run() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let script = r#"fn f {
    if n == 1 {
        printf one
    }
    if n != 1 {
        printf other
    }
    if 'a > b' == 'a > b' {
        printf quoted
    }
    if /bin/pwd o> existing {
        printf path
    }
}
fn g n {
    f
}
fn h {
    let n = 2
    f
}
g 1
h
"#;
    fs::write(dir.join("test.rush"), script).unwrap();
    assert!(run(dir, true).status.success());
    assert!(!dir.join("existing").exists());
    let out = run(dir, false);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"onequotedpathotherquotedpath");
    assert!(dir.join("existing").is_file());
}

#[test]
fn quoted_append_paths_do_not_start_a_comparison() {
    for (cmd, path) in [
        ("pwd>>'x < y'", "x < y"),
        ("pwd>>'x + 2>y'", "x + 2>y"),
        (r#"pwd>>"x < y""#, "x < y"),
        (r#"pwd>>"x + 2>y""#, "x + 2>y"),
        (r"pwd>>x\ \<\ y", "x < y"),
        ("pwd>>'x + 1 == 2>y'", "x + 1 == 2>y"),
        ("pwd>>'x + 1 != 2>y'", "x + 1 != 2>y"),
        (r#"pwd>>"x + 1 == 2>y""#, "x + 1 == 2>y"),
        (r#"pwd>>"x + 1 != 2>y""#, "x + 1 != 2>y"),
        (r#""pwd">>'x + 1 == 2>y'"#, "x + 1 == 2>y"),
        (r#""pwd">>'x + 1 != 2>y'"#, "x + 1 != 2>y"),
        (r#""pwd">>"x + 1 == 2>y""#, "x + 1 == 2>y"),
        (r#""pwd">>"x + 1 != 2>y""#, "x + 1 != 2>y"),
        (r"pwd>>x\ +\ 1\ ==\ 2\>y", "x + 1 == 2>y"),
        (r"pwd>>x\ +\ 1\ !=\ 2\>y", "x + 1 != 2>y"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join(path), b"keep\0").unwrap();
        let source = format!("if {cmd} {{\nprintf hit\n}}\n");
        fs::write(dir.join("test.rush"), &source).unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            assert!(out.status.success(), "{source}: {out:?}");
            let mut expected = b"keep\0".to_vec();
            if !check {
                assert_eq!(out.stdout, b"hit");
                expected.extend_from_slice(
                    format!("{}\n", dir.canonicalize().unwrap().display()).as_bytes(),
                );
            }
            assert_eq!(fs::read(dir.join(path)).unwrap(), expected, "{source}");
        }
    }
}

#[test]
fn compact_two_and_less_than_are_only_whole_header_comparisons() {
    for (header, expected) in [
        ("2>0", true),
        ("2> 1", true),
        ("2>3", false),
        ("2>$n", true),
        ("2> $n + 1", false),
        ("$n + 2>0", true),
        ("1 + 2> 3", false),
        ("2 < 1", false),
        ("1 < 2", true),
        ("n < 2", true),
        ("1 + 1 < 3", true),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        for name in ["0", "1", "2", "3"] {
            fs::write(dir.join(name), b"keep\0\xff").unwrap();
        }
        let source = format!("let n = 1\nif {header} {{\nprintf hit\n}}\n");
        fs::write(dir.join("test.rush"), &source).unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            assert!(out.status.success(), "{source}: {out:?}");
            if !check {
                assert_eq!(
                    out.stdout,
                    if expected { &b"hit"[..] } else { b"" },
                    "{source}"
                );
            }
            for name in ["0", "1", "2", "3"] {
                assert_eq!(fs::read(dir.join(name)).unwrap(), b"keep\0\xff", "{source}");
            }
        }
    }
}

#[test]
fn condition_redirects_cannot_hide_in_command_stages() {
    for prefix in ["", "true && ", "false || ", "true | "] {
        for cmd in [
            "probe < 0",
            "probe <'0'",
            "./probe <0",
            "probe 2>existing",
            "probe 2>'existing'",
            "./probe 2>existing",
            "probe 2>existing <0",
            "probe <0 2>existing",
            "probe 2>0",
            "probe 2>existing o>0",
            "probe o>0 <existing",
            "probe 2>>existing <0",
            "probe <0 2>&1",
            "grep -E ^[[:upper:]]+[0]$ < $input 2>$err",
            "grep -E ^[[:upper:]]+[0]$ 2>$err < $input",
        ] {
            assert_rejected_with_bindings(
                &format!("{prefix}{cmd}"),
                "0",
                "let input = '0'\nlet err = 'existing'",
            );
        }
    }
}

#[test]
fn integer_ordering_does_not_invoke_commands_or_open_files() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("probe"), "#!/bin/sh\nprintf called > invoked\n").unwrap();
    fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
    for name in ["1", "n", "result.status"] {
        std::os::unix::fs::symlink("probe", dir.join(name)).unwrap();
    }
    let mut script = String::from("let n = 1\nlet result = false\n");
    for lhs in ["1", "$n", "n", "result.status"] {
        for comparison in ["> 0", ">= 1"] {
            script.push_str(&format!("if {lhs} {comparison} {{\nprintf g\n}}\n"));
        }
    }
    for lhs in ["1", "$n"] {
        for comparison in ["< 2", "<= 1"] {
            script.push_str(&format!("if {lhs} {comparison} {{\nprintf l\n}}\n"));
        }
    }
    fs::write(dir.join("test.rush"), script).unwrap();
    for check in [true, false] {
        let out = run(dir, check);
        assert!(out.status.success(), "{out:?}");
        if !check {
            assert_eq!(out.stdout, b"ggggggggllll");
        }
        for marker in ["invoked", "0", "2", "="] {
            assert!(!dir.join(marker).exists(), "created {marker}");
        }
    }
}

#[test]
fn integer_arithmetic_in_let_and_on_both_sides_of_a_comparison() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let script = r#"let n = 2 + 3 * 4
let m = $n - 2 - 1
if $m - 1 > 2 * 4 {
    printf yes
}
if $n + 1 == 20 / 2 + 5 {
    printf equal
}
if 1 - 4 * 2 / 3 >= 0 {
    printf wrong
} else {
    printf negative
}
if -7 % 3 == -1 {
    printf remainder
}
if -9223372036854775808 - -9223372036854775808 == 0 {
    printf min
}
fn calc x {
    let y = $x + 1
    if $y - 1 > 0 {
        printf %s $y
    }
}
calc 8 | cat
"#;
    fs::write(dir.join("test.rush"), script).unwrap();
    let checked = run(dir, true);
    assert!(checked.status.success(), "{checked:?}");
    let out = run(dir, false);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"yesequalnegativeremaindermin9");
    for name in ["0", "2", "4"] {
        assert!(!dir.join(name).exists());
    }
}

#[test]
fn arithmetic_syntax_errors_precede_writes_and_runtime_errors_never_fall_back() {
    for test in [
        "let x = 1 + 2>existing",
        "let x = 1 - 2 > existing",
        "let x = 9223372036854775808 + 1 o> existing",
        "let x = 1 + typo",
        "let x = 1 +",
        "if 1 - 1 > 2 + {\n}",
        "if 1 - 1 > 2 o> existing {\n}",
        "if $n + 2>existing {\n}",
        "if $n-1 > 0 {\n}",
        "if $n -1 > 0 {\n}",
        "if $n - 1>0 {\n}",
    ] {
        assert_rejected_before_writes(&format!("let n = 3\n{test}"));
    }
    for expr in [
        "1 / 0",
        "2 % 0",
        "9223372036854775807 + 1",
        "-9223372036854775808 - 1",
        "9223372036854775807 * 2",
        "-9223372036854775808 / -1",
        "-9223372036854775808 % -1",
        "$n + 1",
        "$n",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(
            dir.join("test.rush"),
            format!(
                "let n = 'pwd'\nif {expr} > 0 {{\nprintf bad > inside\n}}\nprintf bad > later\n"
            ),
        )
        .unwrap();
        let out = run(dir, false);
        assert_eq!(out.status.code(), Some(2), "{expr}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("2 行目"));
        for marker in ["0", "inside", "later"] {
            assert!(!dir.join(marker).exists(), "{expr}: {marker}");
        }
    }
}

#[test]
fn ordinary_commands_keep_their_redirect_syntax() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("1-typo"),
        "#!/bin/sh\nprintf output\nprintf error >&2\n",
    )
    .unwrap();
    fs::set_permissions(dir.join("1-typo"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        dir.join("test.rush"),
        r#"1-typo
1-typo > existing 2> errors
1-typo >> existing 2>> errors
cat < existing
1-typo 2>&1 | cat > merged
"#,
    )
    .unwrap();
    let checked = run(dir, true);
    assert!(checked.status.success(), "{checked:?}");
    for path in ["existing", "errors", "merged"] {
        assert!(!dir.join(path).exists());
    }
    let out = run(dir, false);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"outputoutputoutput");
    assert_eq!(fs::read(dir.join("existing")).unwrap(), b"outputoutput");
    assert_eq!(fs::read(dir.join("errors")).unwrap(), b"errorerror");
    assert_eq!(fs::read(dir.join("merged")).unwrap(), b"outputerror");
}

#[test]
fn comparisons_and_explicit_command_redirects_remain_distinct() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("test.rush"),
        r#"let n = 1
if $n == 1 {
    printf equal
}
if $n != '1' {
    printf different
}
if printf '>' o> 0 {
    printf written
}
if cat 0 {
    printf read
}
if pwd o> out {
    printf pwd
}
if printf '<=' {
    printf literal
}
if printf '>' >> 0 {
    printf appended
}
if '$n > 0' == '$n > 0' {
    printf quoted
}
let data = printf bytes
if cat <<< $data.stdout {
    printf read
}
if cat o>> 0 <<< $data.stdout {
    printf saved
}
"#,
    )
    .unwrap();
    let checked = run(dir, true);
    assert!(checked.status.success(), "{checked:?}");
    assert!(!dir.join("0").exists());
    let out = run(dir, false);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        out.stdout,
        b"equaldifferentwritten>readpwd<=literalappendedquotedbytesreadsaved"
    );
    assert_eq!(fs::read(dir.join("0")).unwrap(), b">>bytes");
    assert!(dir.join("out").is_file());
}

#[test]
fn values_are_never_commands() {
    // Whatever follows a value, a condition can only be one comparison.
    for test in [
        "$n",
        "$n x",
        "$n -",
        "$n +typo",
        "$n +max (1, 2)",
        "$n + 1 +typo",
        "$n a=b",
        "$n '-1'",
        "$n x + 1",
        "$n /etc/hosts",
        "n + 1 +typo",
        "n x",
        "1 x",
        "true && $n x",
        "true | $n x",
    ] {
        for op in [
            "",
            " > existing",
            " < existing",
            " 2>existing",
            " >> existing",
            " | cat",
        ] {
            assert_rejected_before_writes(&format!("let n = './n'\nif {test}{op} {{\n}}"));
        }
    }
    for test in [
        "n/( n + 1 ) > existing",
        "1-2-typo > existing",
        "1--2-typo > existing",
        "1e-3-2-typo > existing",
        "1-2-typo x > existing",
        "6/2-typo > existing",
        "6/n+typo > existing",
        "1+2 -typo > existing",
        "n+1 -max (1, 2) > existing",
        "1+2 typo > existing",
        "1-2 -typo > existing",
        "n/2 -typo > existing",
        "1+typo -typo > existing",
        "'a'+1 -typo > existing",
        "x.y -max (1, 2) > existing",
        "n-typo > existing",
        "1%2/( 1 + 2 ) == 0",
        "1-n-typo>existing",
        "n-1-typo > existing",
        "1-typo*2 > existing",
        "1-typo + 2 > existing",
        "1-typo -2 > existing",
        "1-max (1, 2) > existing",
        "1-typo == 0",
        "true && 1+2 -typo > existing",
    ] {
        assert_rejected_before_writes(&format!("let n = './n'\nif {test} {{\n}}"));
    }
    for source in [
        "$n",
        "$n x > existing",
        "$env.HOME x",
        "@text x",
        "printf x | $n",
        "printf x | cat | $n > existing",
        "true && $n x",
        "false || $n",
        "$n &",
        "try: $n x",
        "let r = ($n x).text()",
        "let r = printf x | $n",
        "let j = spawn $n x",
        "for x in ($n x).lines() {\n}",
        "for x in stream lines $n x {\n}",
        "if false {\n$n x\n}",
        "fn f {\n$n x\n}",
        "fn f c {\n$c x\n}\nf ./n",
        "fn show x {\nprintf %s $x\n}\nshow \"end\\\" | $n",
    ] {
        assert_rejected_before_writes(&format!("let n = './n'\n{source}"));
    }
    // These wrappers take a command as an argument. Aliases can introduce
    // them, so they are rejected when they run, not by --check.
    for source in [
        "alias x $n hi\nx",
        "alias a='alias b'\na $n hi\nb",
        "pin p $n hi",
        "alias save='pin p'\nsave $n hi",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("n"), "#!/bin/sh\nprintf called > invoked\n").unwrap();
        fs::set_permissions(dir.join("n"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("test.rush"), format!("let n = './n'\n{source}\n")).unwrap();
        let out = run(dir, false);
        assert_eq!(out.status.code(), Some(2), "{source}: {out:?}");
        assert!(!dir.join("invoked").exists(), "{source}");
    }
    // An alias stores plain words. It must not turn a value into a command,
    // however many wrappers it goes through.
    for (setup, value) in [
        ("let c = './n'", "$c"),
        ("pin text printf %s './n'", "@text"),
    ] {
        for (source, valid) in [
            ("alias save pin p VALUE\nsave", false),
            ("alias save pin p VALUE x\nsave y", false),
            ("alias mk alias x VALUE\nmk\nx", false),
            ("alias mk alias x pin p VALUE\nmk\nx", false),
            ("alias mk alias x\nmk VALUE\nx", false),
            ("alias mk alias x pin p\nmk VALUE\nx", false),
            ("alias a alias\na x pin p VALUE\nx", false),
            ("fn f v {\nalias save pin p $v\n}\nf './n'\nsave", false),
            ("alias save pin p ./n VALUE\nsave", true),
            ("alias mk alias x ./n VALUE\nmk\nx", true),
            ("alias save pin p env VALUE\nsave", true),
        ] {
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            fs::write(dir.join("n"), "#!/bin/sh\nprintf called > invoked\n").unwrap();
            fs::set_permissions(dir.join("n"), fs::Permissions::from_mode(0o700)).unwrap();
            let source = format!("{setup}\n{}\n", source.replace("VALUE", value));
            fs::write(dir.join("test.rush"), &source).unwrap();
            let out = run(dir, false);
            assert_eq!(out.status.success(), valid, "{source}: {out:?}");
            assert_eq!(dir.join("invoked").exists(), valid, "{source}: {out:?}");
        }
    }
    // Values remain ordinary arguments, input and redirect targets.
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let script = r#"let c = 'printf'
let file = 'out'
let data = printf bytes
printf '%s;' $c
env $c 'env;'
printf saved > $file
cat <<< $data.stdout
alias say printf $c
say
pin p printf %s $c
if env $c x o> /dev/null {
    printf ok
}
"#;
    fs::write(dir.join("test.rush"), script).unwrap();
    assert!(run(dir, true).status.success());
    let out = run(dir, false);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("printf;env;bytesprintf"), "{stdout}");
    assert!(stdout.ends_with("ok"), "{stdout}");
    assert_eq!(fs::read(dir.join("out")).unwrap(), b"saved");
}

#[test]
fn only_condition_headers_treat_o_as_part_of_the_redirect() {
    for (op, initial) in [(">", ""), (">>", "seed")] {
        let command = format!("printf '%s' o{op}out");
        for (source, written) in [
            (command.clone(), "o"),
            (format!("if true {{\n{command}\n}}"), "o"),
            (format!("let captured = {command}"), "o"),
            (format!("true | {command}"), "o"),
            (format!("{command} | cat"), "o"),
            (format!("if printf '%s' x o{op}out {{\n}}"), "x"),
        ] {
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            fs::write(dir.join("out"), "seed").unwrap();
            fs::write(dir.join("test.rush"), format!("{source}\n")).unwrap();
            let checked = run(dir, true);
            assert!(checked.status.success(), "{source}: {checked:?}");
            assert_eq!(fs::read(dir.join("out")).unwrap(), b"seed", "{source}");
            let out = run(dir, false);
            assert!(out.status.success(), "{source}: {out:?}");
            assert!(out.stdout.is_empty(), "{source}: {out:?}");
            assert_eq!(
                fs::read(dir.join("out")).unwrap(),
                format!("{initial}{written}").as_bytes(),
                "{source}"
            );
        }
    }
}

#[test]
fn condition_redirect_spelling_can_be_literal_or_part_of_a_path() {
    for (argument, path, written) in [
        ("'o>out'", "saved", "o>out"),
        (r#""o>>out""#, "saved", "o>>out"),
        (r"o\>out", "saved", "o>out"),
        (r"o\>\>out", "saved", "o>>out"),
        ("x", "o", "x"),
        ("x", "'o>out'", "x"),
        ("x", r"o\>\>out", "x"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let source = format!("if printf '%s' {argument} o>{path} {{\n}}\n");
        fs::write(dir.join("test.rush"), &source).unwrap();
        let target = dir.join(path.replace(['\'', '\\'], ""));
        let checked = run(dir, true);
        assert!(checked.status.success(), "{source}: {checked:?}");
        assert!(!target.exists() && !dir.join("out").exists(), "{source}");
        let out = run(dir, false);
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(fs::read(target).unwrap(), written.as_bytes(), "{source}");
        assert!(!dir.join("out").exists(), "{source}");
    }
}

#[test]
fn unbound_comparisons_never_run_a_command_with_redirected_io() {
    for prefix in ["", "true && ", "false || ", "true | "] {
        for condition in [
            "probe <= 0",
            "probe<= 0",
            "probe <=0",
            "probe<=0",
            "probe\t<=\t0",
            "probe + 2>=0",
            "probe - 2>= 0",
            "probe * 2>=0",
            "probe / 2>=0",
            "probe % 2>=0",
            "probe + o>=0",
            "probe o>= 0",
            "probe 2>=0",
        ] {
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            fs::write(dir.join("probe"), "#!/bin/sh\nprintf called > invoked\n").unwrap();
            fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
            let source = format!(
                "printf before > earlier\nif {prefix}{condition} {{\nprintf ran > existing\n}}\nprintf after > later\n"
            );
            fs::write(dir.join("test.rush"), &source).unwrap();
            let files = [
                ("=", "equals"),
                ("=0", "zero\0bytes\n"),
                ("existing", "keep"),
            ];
            for (name, content) in files {
                fs::write(dir.join(name), content).unwrap();
            }
            for check in [true, false] {
                let out = run(dir, check);
                let label = format!("{source} check={check}: {out:?}");
                assert_eq!(out.status.code(), Some(2), "{label}");
                assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{label}");
                for marker in ["earlier", "invoked", "later"] {
                    assert!(!dir.join(marker).exists(), "{label} created {marker}");
                }
                for (name, content) in files {
                    assert_eq!(
                        fs::read(dir.join(name)).unwrap(),
                        content.as_bytes(),
                        "{label}: {name}"
                    );
                }
            }
        }
    }
}

#[test]
fn missing_spaces_must_not_turn_operands_into_redirects() {
    for prefix in ["", "true && ", "false || ", "true | ", "true || "] {
        for args in [
            "+ 2>0",
            "- 2> 0",
            "* 2>-1",
            "/ 2>0",
            "% 2>0",
            "+ 1 - 2>0",
            "+ 2>limit",
            "+ 2>$file",
            "+ 2>0 o>existing",
            "+ 2>0 2>&1",
            "+ o>0",
            "- o> 0",
            "* o>-1",
            "/ o>limit",
            "% o>$file",
            "+ 1 - o>0",
            "+ o>0 2>&1",
        ] {
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            fs::write(
                dir.join("probe"),
                "#!/bin/sh\nprintf called > invoked\nprintf err >&2\n",
            )
            .unwrap();
            fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
            let source = format!(
                "let o = 2\nlet limit = 1\nlet file = 'existing'\nprintf ran > earlier\nif {prefix}probe {args} {{\nprintf hit\n}}\nprintf ran > later\n"
            );
            fs::write(dir.join("test.rush"), &source).unwrap();
            let files = ["0", "-1", "existing", "limit"];
            for file in files {
                fs::write(dir.join(file), b"keep\0\xff").unwrap();
            }
            for check in [true, false] {
                let out = run(dir, check);
                assert_eq!(
                    out.status.code(),
                    Some(2),
                    "{source} check={check}: {out:?}"
                );
                for file in files {
                    assert_eq!(fs::read(dir.join(file)).unwrap(), b"keep\0\xff", "{source}");
                }
                for marker in ["earlier", "invoked", "later"] {
                    assert!(!dir.join(marker).exists(), "{source}: {marker}");
                }
            }
        }
    }
}

#[test]
fn stdout_redirect_is_explicit_outside_a_bound_operand_position() {
    for (bindings, condition, expected) in [
        ("", "probe + o>0", "out"),
        ("let o = 2", "probe o>0", "out"),
        ("let o = 2", "true && probe '+' o>0", "out"),
        ("let o = 2", "false || probe + o>'0'", "out"),
        ("let o = 2", "./probe + o>0", "out"),
        ("let o = 2", "probe + o>>0", "keepout"),
        ("let o = 2", "probe + 1 o>0", "out"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("probe"), "#!/bin/sh\nprintf out\n").unwrap();
        fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("0"), "keep").unwrap();
        let script = format!("{bindings}\nif {condition} {{\nprintf hit\n}}\n");
        fs::write(dir.join("test.rush"), &script).unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            assert!(out.status.success(), "{script}: {out:?}");
            if !check {
                assert_eq!(out.stdout, b"hit");
            }
            assert_eq!(
                fs::read_to_string(dir.join("0")).unwrap(),
                if check { "keep" } else { expected },
                "{script}"
            );
        }
    }
    assert_rejected_before_writes("fn f o {\nif true && probe + o>0 {\n}\n}\nf 2");
}

#[test]
fn condition_stderr_append_keeps_its_destination_and_bytes() {
    for (condition, file, written) in [
        ("probe 2>>0", "0", "keeperr"),
        ("true && probe '+' 2>>0", "0", "keeperr"),
        ("probe + 2>>'0'", "0", "keeperr"),
        ("./probe + 2>>0", "0", "keeperr"),
        ("probe - 2>>existing", "existing", "keeperr"),
        ("probe + 1 2>>0", "0", "keeperr"),
        ("probe + 2>>0", "0", "keeperr"),
        ("probe x + 2>>0", "0", "keeperr"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("probe"), "#!/bin/sh\nprintf err >&2\n").unwrap();
        fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join(file), b"keep").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("if {condition} {{\nprintf hit\n}}\n"),
        )
        .unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            assert!(out.status.success(), "{condition}: {out:?}");
            if !check {
                assert_eq!(out.stdout, b"hit");
            }
            assert_eq!(
                fs::read_to_string(dir.join(file)).unwrap(),
                if check { "keep" } else { written },
                "{condition}"
            );
        }
    }
}

#[test]
fn equals_at_the_start_of_a_redirect_path_is_unambiguous_when_separated() {
    for (source, expected) in [
        ("printf ok 2>=0", ""),
        ("if printf ok 2>>'=0' {\n}", "keep"),
        ("if printf ok 2>> =0 {\n}", "keep"),
        ("if printf ok o>'=0' {\n}", "ok"),
        ("if printf ok o> =0 {\n}", "ok"),
        ("if printf ok 2>>errors {\n}", "keep"),
        ("if 2 >= 0 {\nprintf ok\n}", "keep"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("=0"), "keep").unwrap();
        fs::write(dir.join("test.rush"), format!("{source}\n")).unwrap();
        for check in [true, false] {
            let out = run(dir, check);
            assert!(out.status.success(), "{source}: {out:?}");
            assert_eq!(
                fs::read_to_string(dir.join("=0")).unwrap(),
                if check { "keep" } else { expected },
                "{source}: {out:?}"
            );
        }
    }
}

#[test]
fn condition_filename_arguments_and_bound_less_or_equal_still_work() {
    for (condition, expected) in [
        ("cat input", "data:hit"),
        ("cat '='", "equals:hit"),
        (r#"cat "=""#, "equals:hit"),
        ("$n <= 0", ":hit"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("input"), "data").unwrap();
        fs::write(dir.join("="), "equals").unwrap();
        fs::write(
            dir.join("test.rush"),
            format!("let n = 0\nif {condition} {{\nprintf :hit\n}}\n"),
        )
        .unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{condition}: {checked:?}");
        assert!(
            checked.stdout.starts_with("構文 OK".as_bytes()),
            "{condition}: {checked:?}"
        );
        let out = run(dir, false);
        assert!(out.status.success(), "{condition}: {out:?}");
        assert_eq!(out.stdout, expected.as_bytes(), "{condition}");
    }
}

#[test]
fn arithmetic_comparisons_cannot_fall_through_to_condition_commands() {
    for op in ["+", "-", "*", "/", "%"] {
        for (prefix, expression) in [
            ("true &&", "probe @ 1 == 2 2>existing"),
            ("false ||", "probe @ 1 != 2 o>existing"),
            ("true |", "probe @ 1 == 2"),
            ("true &&", "probe @ 1== 2 o>existing"),
            ("false ||", "probe @ 1 ==2 2>existing"),
            ("true |", "probe@ 1 != 2 2>existing"),
            ("true &&", "probe @1 == 2 o>existing"),
            ("false ||", "probe@1 == 2 2>existing"),
            ("true &&", "probe@1==2 o>existing"),
            ("false &&", "probe @ 1!=2 2>existing"),
            ("true &&", "probe @ 1 2>&1 == 2 o>existing"),
            ("true |", "probe @ 1 @ 3!=2 2>existing"),
            ("true ||", "probe @ 1 == 2 o>existing"),
        ] {
            let tmp = tempdir().unwrap();
            let dir = tmp.path();
            let expression = expression.replace('@', op);
            // Install the exact command word a shell fallback would try, even probe/1.
            let head = expression.split_whitespace().next().unwrap();
            let probe = dir.join(head.trim_end_matches('/'));
            fs::create_dir_all(probe.parent().unwrap()).unwrap();
            fs::write(&probe, "#!/bin/sh\nprintf called > invoked\n").unwrap();
            fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
            let source = format!(
                "printf before > earlier\nif {prefix} {expression} {{\n}}\nprintf after > later\n"
            );
            fs::write(dir.join("test.rush"), &source).unwrap();
            let original = b"keep\0these bytes\n";
            fs::write(dir.join("existing"), original).unwrap();
            for check in [true, false] {
                let out = run(dir, check);
                let label = format!("{source} check={check}: {out:?}");
                assert_eq!(out.status.code(), Some(2), "{label}");
                for marker in ["earlier", "invoked", "later"] {
                    assert!(!dir.join(marker).exists(), "{label} created {marker}");
                }
                assert_eq!(fs::read(dir.join("existing")).unwrap(), original, "{label}");
            }
        }
    }
    assert_rejected_before_writes("if false {\nif true && probe + 1 == 2 2>existing {\n}\n}");
}

#[test]
fn literal_comparisons_and_arithmetic_arguments_remain_command_syntax() {
    for (condition, expected, existing) in [
        ("true && printf '%s' '=='", "==", "keep"),
        (r"false || printf '%s' \=\=", "==", "keep"),
        ("printf '%s' abc==def", "abc==def", "keep"),
        ("[ x != y ]", "", "keep"),
        ("[ /tmp != /usr ]", "", "keep"),
        ("true && [ /1 != /2 ]", "", "keep"),
        ("false || [ -1 != -2 ]", "", "keep"),
        ("true | [ / != /tmp ]", "", "keep"),
        ("test /tmp != /usr", "", "keep"),
        ("test -1 != -2", "", "keep"),
        ("probe /tmp != /usr", "/tmp != /usr", "keep"),
        ("probe + 1", "+ 1", "keep"),
        ("true && probe + 1 o>existing", "", "+ 1"),
        ("true && probe + 1 '==' 2", "+ 1 == 2", "keep"),
        (r"true && probe + 1 \!\= 2", "+ 1 != 2", "keep"),
        ("false || probe --key=a==b", "--key=a==b", "keep"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("probe"), "#!/bin/sh\nprintf '%s' \"$*\"\n").unwrap();
        fs::set_permissions(dir.join("probe"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("existing"), "keep").unwrap();
        let source = format!("if {condition} {{\nprintf :hit\n}}\n");
        fs::write(dir.join("test.rush"), &source).unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{source}: {checked:?}");
        assert_eq!(fs::read(dir.join("existing")).unwrap(), b"keep", "{source}");
        let out = run(dir, false);
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(out.stdout, format!("{expected}:hit").as_bytes(), "{source}");
        assert_eq!(
            fs::read(dir.join("existing")).unwrap(),
            existing.as_bytes(),
            "{source}"
        );
    }
}

#[test]
fn arithmetic_less_than_cannot_become_condition_input_redirection() {
    for condition in [
        "true && probe + 2 < 0 2>existing",
        "false || probe - 2 < 0 o>existing",
        "true | probe * 2 < 0 2>existing",
        "probe / 2 < 0 2>existing | true",
        "true || probe % 2 < 0 o>existing",
        "probe + 2 < 0",
        "probe + 2 < 0 2>&1 && true",
        "false && probe + 2 2>&1 < 0 o>existing",
        "true && probe+2<0 2>existing",
        "false || probe +2<0 o>existing",
        "true | probe + 2<0 2>existing",
        "true && probe + 2 <0 2>existing",
        "true && probe + 2< 0 2>existing",
        "probe - -2 < 0 2>existing",
        "probe + 1 * 2 < 0 o>existing",
        "probe + 2 2>existing <0",
        "probe + 2>&1 2 <0 2>existing",
        "probe + 2 2>&1 < 0 2>existing",
        "true && probe+1+2<0 2>existing",
        "true && 1+2<0 2>existing",
        "true && probe +1+2<0 2>existing",
        "false ||probe +1-2*3<0 o>existing",
        "true |probe +1+-2<0 2>existing",
        "true &&probe+1+ 2<0 2>existing",
        "false || probe +1 +2<0 o>existing",
        "true | probe +1+ 2 <0 2>existing",
        "true && probe+1 +2<0 2>existing",
        "probe +1+2 < 0 2>existing",
        "true && probe +1+2 2>&1<0 o>existing",
        "false ||probe +1 2>&1 +2<0 2>existing",
        "true |probe +1+2<0 2>&1 o>existing",
        "true && probe +1+2<0+1 2>existing",
        "false || probe +1+2<0+1+2 o>existing",
        "true && probe +n+n<0 2>existing",
        "probe +1+2<n+n 2>existing",
        "true && probe +1 +n<0 2>existing",
        "probe +n+ 2>0",
        "false || probe +1 /n<0 2>existing",
        "true | probe +1 -n<0 o>existing",
        "probe +n +n<0 2>existing",
        "probe -n -n<0 2>existing",
        "probe +n+ o>0",
        "probe +n 2>&1 +n<0 2>existing",
        "probe +n+ 2>0 2>&1",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        for name in [
            "probe",
            "probe+2",
            "probe+1+2",
            "1+2",
            "probe+1+",
            "probe+1",
        ] {
            let path = dir.join(name);
            fs::write(&path, "#!/bin/sh\nprintf called > invoked\n").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let source = format!(
            "let n = 3\nlet o = 2\nprintf before > earlier\nif {condition} {{\nprintf hit\n}}\nprintf after > later\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        // Let +1-2*3 expand so a command fallback can actually reach probe.
        fs::write(dir.join("+1-23"), "").unwrap();
        let files = [
            ("existing", b"keep\0\xff\n"),
            ("0", b"data\0\xfe\n"),
            ("0+1", b"data\0\xfe\n"),
            ("0+1+2", b"data\0\xfe\n"),
            ("n+n", b"data\0\xfe\n"),
        ];
        for (name, bytes) in files {
            fs::write(dir.join(name), bytes).unwrap();
        }
        for check in [true, false] {
            let out = run(dir, check);
            let label = format!("{source} check={check}: {out:?}");
            assert_eq!(out.status.code(), Some(2), "{label}");
            for marker in ["earlier", "invoked", "later"] {
                assert!(!dir.join(marker).exists(), "{label} created {marker}");
            }
            for (name, bytes) in files {
                assert_eq!(
                    fs::read(dir.join(name)).unwrap(),
                    bytes.as_slice(),
                    "{label}: {name}"
                );
            }
        }
    }
}

// Keep both sides of the migration matrix. Each fixture used one plain
// input word, optionally with 2>$err. First prove the old header is rejected
// before side effects, then run the same search via a pipe and stderr append.
fn piped_fixture(dir: &Path, legacy: &str) -> String {
    let source = format!("printf bad > premature\nif {legacy} {{\n}}\n");
    fs::write(dir.join("test.rush"), source).unwrap();
    for check in [true, false] {
        let out = run_bracket_redirect(dir, check, "sample.txt");
        assert_eq!(out.status.code(), Some(2), "{legacy}: {out:?}");
        assert!(!dir.join("premature").exists(), "{legacy}");
    }
    let (before, rest) = legacy
        .rsplit_once(" <")
        .unwrap_or_else(|| panic!("{legacy}"));
    let (file, after) = rest
        .trim_start()
        .split_once(' ')
        .unwrap_or((rest.trim_start(), ""));
    let (gate, cmd) = before.split_at(before.rfind(" && ").map_or(0, |i| i + 4));
    format!("{gate}/bin/cat {file} | {cmd} {after}").replace(" 2>", " 2>>")
}

#[test]
fn condition_pipelines_and_integer_less_than_still_work() {
    for (condition, expected) in [
        ("cat <0", "zero:hit"),
        ("cat - < input", "data:hit"),
        ("probe arg < 0", "arg:zero:hit"),
        ("probe '+' 2 < 0", "+ 2:zero:hit"),
        ("true && probe + 2 < '0'", "+ 2:zero:hit"),
        ("./probe + 2 <0", "+ 2:zero:hit"),
        ("probe + 2 <<< $saved.stdout", "+ 2:data:hit"),
        ("probe - file < input", "- file:data:hit"),
        ("true && probe '+1+2' <0", "+1+2:zero:hit"),
        ("probe -n <0", "-n:zero:hit"),
        ("probe /n <0", "/n:zero:hit"),
        ("probe '+1' '+n' <0", "+1 +n:zero:hit"),
        ("probe -n2 <0", "-n2:zero:hit"),
        ("probe --count=12 <0", "--count=12:zero:hit"),
        ("probe report-1+2.txt <0", "report-1+2.txt:zero:hit"),
        ("probe +2 < file-1", "+2:data:hit"),
        ("probe +1+2 < 1-typo", "+1+2:data:hit"),
        ("probe +1+2 < '0+1'", "+1+2:data:hit"),
        ("7-zip -2 <0", "-2:zero:hit"),
        ("true + 2 && cat <0", "zero:hit"),
        ("$n + 2 < 5", ":hit"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        for (name, output) in [
            ("cat", "printf '%s' \"$line\""),
            ("probe", "printf '%s:%s' \"$*\" \"$line\""),
        ] {
            let path = dir.join(name);
            fs::write(
                &path,
                format!("#!/bin/sh\nread -r line || exit 1\n{output}\n"),
            )
            .unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(dir.join("0"), "zero\n").unwrap();
        for name in ["input", "file-1", "1-typo", "0+1"] {
            fs::write(dir.join(name), "data\n").unwrap();
        }
        std::os::unix::fs::symlink("probe", dir.join("7-zip")).unwrap();
        let migrated;
        let condition = if condition.starts_with('$') || condition.contains("<<<") {
            condition
        } else {
            migrated = piped_fixture(dir, condition);
            &migrated
        };
        let source = format!(
            "let n = 2\nlet saved = printf 'data\\n'\nif {condition} {{\nprintf :hit\n}}\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{source}: {checked:?}");
        let out = run(dir, false);
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(out.stdout, expected.as_bytes(), "{source}");
    }
}

#[test]
fn split_right_operands_cannot_become_condition_stage_redirects() {
    for condition in [
        "true && probe + 2>0+ 1",
        "probe +1+2<0+ 1 2>existing",
        "false || probe + o>0+ 1",
        "true | probe + 2>n+ 1",
        "probe + o>n+ 1 | true",
        "probe + 2>0+ 1 && true",
        "true && probe +1+2<n+ 1 o>existing",
        "false || probe + 2 <0+ 1 2>existing",
        "true | probe +1+2<0+ 1 o>existing",
        "probe +1+2<n+ 1 2>existing | true",
        "true && probe +1+2 2>&1 <0+ 1 o>existing",
        "false || probe +n+ o>0+ 1 2>&1",
        "false && probe + 2>0+ 1",
        "true || probe +1+2<n+ 1 2>existing",
        "true && probe +1e-2+ 2>0",
        "probe + 2>1e-2+ 1",
        "false || probe +1.5E+2+ 2>0",
        "true | probe +1.5E-2+ 2>0",
        "probe + 2>1.5E+2+ 1 | true",
        "true && probe + 2<1.5E-2+ 1 2>existing",
        "true | probe +1e-2+2<1e-2+ 1 o>existing",
        "false && probe + 2>1e-2+ 1",
        "true && 1e-2+1<0 2>existing",
        "true && 1e-2+ 2>0",
        "true && probe +0x1e-2+ 2>0",
        "probe + 2>0x1e-2+ 1",
        "true && probe /1e-2==0 2>existing",
        "true && probe --.5<0 2>existing",
        "true && probe +1e- 2>0",
        "probe + 2>1e- 2",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        for name in ["probe", "1e-2+1", "1e-2+"] {
            let path = dir.join(name);
            fs::write(&path, "#!/bin/sh\nprintf called > invoked\n").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let source = format!(
            "let n = 3\nlet o = 2\nprintf before > earlier\nif {condition} {{\n}}\nprintf after > later\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        let files = [
            ("0", b"zero\0\xfe\n"),
            ("1e-2+", b"data\0\xfc\n"),
            ("1e-", b"incp\0\xf9\n"),
            ("0x1e-2+", b"hexx\0\xf8\n"),
            ("1.5E+2+", b"plus\0\xfb\n"),
            ("1.5E-2+", b"more\0\xfa\n"),
            ("0+", b"zero\0\xfe\n"),
            ("n+", b"name\0\xfd\n"),
            ("existing", b"keep\0\xff\n"),
        ];
        for (name, bytes) in files {
            fs::write(dir.join(name), bytes).unwrap();
        }
        for check in [true, false] {
            let out = run(dir, check);
            let label = format!("{source} check={check}: {out:?}");
            assert_eq!(out.status.code(), Some(2), "{label}");
            for marker in ["earlier", "invoked", "later"] {
                assert!(!dir.join(marker).exists(), "{label} created {marker}");
            }
            for (name, bytes) in files {
                assert_eq!(
                    fs::read(dir.join(name)).unwrap(),
                    bytes.as_slice(),
                    "{label}: {name}"
                );
            }
        }
    }
}

#[test]
fn literal_filenames_in_condition_pipelines_still_work() {
    for (condition, expected, target) in [
        ("true && cat '0+' | probe +1+2 1", "+1+2 1:data:hit", "data"),
        ("true && cat '1e-2+' | probe + 2 1", "+ 2 1:exp:hit", "data"),
        ("true && cat 1e-typo | probe + 2", "+ 2:typo:hit", "data"),
        ("cat 0", "zero:hit", "data"),
        ("probe 2>>0+", ":hit", "dataerr"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let probe = dir.join("probe");
        fs::write(
            &probe,
            "#!/bin/sh\nif [ $# -gt 0 ]; then printf '%s:' \"$*\"; cat; else printf err >&2; fi\n",
        )
        .unwrap();
        fs::set_permissions(probe, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("0"), "zero").unwrap();
        fs::write(dir.join("0+"), "data").unwrap();
        fs::write(dir.join("1e-2+"), "exp").unwrap();
        fs::write(dir.join("1e-typo"), "typo").unwrap();
        let source = format!("if {condition} {{\nprintf :hit\n}}\n");
        fs::write(dir.join("test.rush"), &source).unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{source}: {checked:?}");
        assert_eq!(fs::read(dir.join("0+")).unwrap(), b"data", "{source}");
        let out = run(dir, false);
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(out.stdout, expected.as_bytes(), "{source}");
        assert_eq!(
            fs::read(dir.join("0+")).unwrap(),
            target.as_bytes(),
            "{source}"
        );
    }
}

#[test]
fn grouped_and_unsupported_arithmetic_cannot_become_condition_redirects() {
    for condition in [
        "true && probe +(1+2)+ 2>0",
        "probe +(1+2)<0 2>existing",
        "true && probe +( 1 + 2 )+ 2>0",
        "false || probe +( 1 + 2 )<0 2>existing",
        "true | probe + ( 1 + 2 ) + 2>0",
        "false || probe +(1+2)+ o>0",
        "true && probe +((1+2)*3)+ 2>0",
        "true && probe +(1e-2+2)+ 2>0",
        "true && probe +(a+b)+ 2>0",
        "true && probe +(a+b)<0 2>existing",
        "true && probe +len(n)+ 2>0",
        "true && probe +len(1+2)<0 2>existing",
        "true && probe +n[0]+ 2>0",
        "true && probe +n[ 0 ]+ 2>0",
        "true && probe +max(1, 2)+ 2>0",
        "true && probe +1^2+ 2>0",
        "true && probe +~1+ 2>0",
        "true && probe +!n+ 2>0",
        "true && probe --(1+2)+ 2>0",
        "true && probe --(1+2)<0 2>existing",
        "probe+(1+2)+ 2>0",
        "probe+(1+2)<0 2>existing",
        "true && 1+(2+3)+ 2>0",
        "true && 1+(2+3)<0 2>existing",
        "probe + 2>(1+2)+ 1",
        "probe + 2>( 1 + 2 )",
        "probe + 2<(1+2) 2>existing",
        "probe + 2>1^2+ 1",
        "probe + 2>~1",
        "true && probe +(1+2)==0",
        "false || probe +( 1 + 2 ) == 0",
        "true && probe +( 1 + 2 )==0",
        "true && probe +(1+2)+ 2>&1 2>0",
        "true && probe +( 1 + 2 ) 2>&1 <0 2>existing",
        "true && probe +1 +- 2>0",
        "probe +1 +- 2<0 2>existing",
        "false || probe +1 +- o>0",
        "true | probe +1 ** 2>0",
        "true && probe +1 // 2>0",
        "true && probe +1 ++ 2>0",
        "true && probe +1 --- 2>0",
        "true && probe +- 2>0",
        "true && probe +1 +foo+ 2>0",
        "true && probe +1 +foo<0 2>existing",
        "true && probe +foo+ 2>0",
        "true && probe + 2>+- 1",
        "true && probe +( 1 + 2 )+- 2>0",
        "true && probe --max(1, 2)<0 2>existing",
        "true && probe +max(1 , 2)+ 2>0",
        "probe +max(1 , 2)<0 2>existing",
        "false || probe +max(1 , 2)+ o>0",
        "true && probe +max(1+2,3+4)+ 2>0",
        "probe +max(1+2,3+4)<0 2>existing",
        "false || probe +max(1+2,3+4)+ o>0",
        "true | probe +max(1+2 , 3+4)+ 2>0",
        "true && probe +1/max(1+2,3+4)+ 2>0",
        "true && probe + max ( 1 , 2 ) + 2>0",
        "true && probe +a[1..2]+ 2>0",
        "true && probe +1 --n+ 2>0",
        "probe +1 --n<0 2>existing",
        "false || probe +1 --n+ o>0",
        "true && probe --n+ 2>0",
        "true && probe --n+1<0 2>existing",
        "true && probe +max(1 , 2)==0",
        "true && probe +1 --n==0",
        "true && probe +max (1+2,3+4)+ 2>0",
        "probe +max (1+2,3+4)<0 2>existing",
        "false || probe +max (1+2,3+4)+ o>0",
        "true | probe -max (1+2,3+4)+ 2>0",
        "true && probe +1 -max (1+2,3+4)+ 2>0",
        "true && probe +max ( 1 , 2 ) + 2>0",
        "probe +max ( 1 , 2 ) <0 2>existing",
        "true && probe +max [0]+ 2>0",
        "true && probe +max.get (1+2)+ 2>0",
        "true && probe -n (1+2)+ 2>0",
        "true && probe +max (1+2)==0",
        "true && probe +1 /max (1+2,3+4)+ 2>0",
        "probe +1 /max (1+2,3+4)<0 2>existing",
        "false || probe +1 /max (1+2,3+4)+ o>0",
        "true | probe /max (1+2,3+4)+ 2>0",
        "probe /max (1+2,3+4)<0 2>existing",
        "true && probe +1 /max [0]+ 2>0",
        "true && probe +1 /max.get (1+2)+ 2>0",
        "true && probe +1 /max == 0",
        "true && probe +1 /max==0",
        "true && probe +1 /max + 2>0",
        "true && probe +1 /max(1/2,3/4) + 2>0",
        "probe +1 /max(1/2,3/4)<0 2>existing",
        "false || probe +1 /max(1/2,3/4) + o>0",
        "true && probe +1 /a/max(1/2,3/4)<0 2>existing",
        "true && probe +1 /a/max(1/2,3/4) + 2>0",
        "true && probe +1 /1/max(1/2,3/4)<0 2>existing",
        "true && probe +1 /max(1/2,3/4)/ 2>0",
        "true && probe +1 /1/max (1/2,3/4) + 2>0",
        "probe +1 /1/max (1/2,3/4)<0 2>existing",
        "false || probe +1 /1/max (1/2,3/4) + o>0",
        "true && probe +1 /a/b/max (1/2,3/4) + 2>0",
        "true && probe +1 /1/max [0]+ 2>0",
        "true && probe +1 /1/max + 2>0",
        "true && probe +1 /1/max == 0",
        "probe + 2>max (1,2)",
        "true && probe + 2>max ( 1 , 2 )",
        "false || probe + o>max (1,2)",
        "true | probe + 2<max (1,2) 2>existing",
        "probe + 2>arr [0]",
        "probe + 2>max.get (1,2)",
        "probe + 2>foo + 1",
        "probe + 2>foo +1",
        "probe + 2>foo+ 1",
        "false || probe + o>foo+ 1",
        "true | probe + 2<foo+ 1 2>existing",
        "probe + 2>foo- 1",
        "probe + 2>foo* 1",
        "probe + 2>foo/ 1",
        "probe + 2>foo+1",
        "probe + 2>1+foo",
        "probe + 2>foo+bar+ 1",
        "true && probe -max [ 0 ] + 2>0",
        "false || probe -max [ 0 ] + o>0",
        "true | probe -max [ 0 ] + 2<0 2>existing",
        "true && probe -max [ 0 ] <0 2>existing",
        "true && probe -max [0] + 2>0",
        "true && probe -max [0]+ 2>0",
        "true && probe -max [0] == 0",
        "probe + 2>0==1",
        "probe + 2>0!=1",
        "false || probe + o>0==1",
        "true | probe + 2<0==1 2>existing",
        "probe + 2>foo==1",
        "probe + 2>foo!=1",
        "true && probe -max ^2 + 2>0",
        "true && probe -max ^2+ 2>0",
        "true && probe -max ^2 == 0",
        "probe + 2>foo<0",
        "probe + 2>foo < 0",
        "false || probe + o>foo<0",
        "probe + 2>foo < $n",
        "probe + 2>foo < n",
        "probe + 2>foo<bar<0",
        "probe + 2>foo<bar+ 1",
        "probe + 2>foo<bar==1",
        "true && probe ^2 + 2>0",
        "true && probe ^2+ 2>0",
        "true && probe ^2 == 0",
        "true && probe +1 ^2<0 2>existing",
        "probe + 2>foo +bar + 1",
        "false || probe + o>foo +bar + 1",
        "true | probe + 2<foo +bar + 1 2>existing",
        "probe + 2>foo +bar +baz + 1",
        "probe + 2>foo -bar + 1",
        "probe + 2>foo +bar (1,2)",
        "probe + 2>foo +bar",
        "probe ^2+1<0 2>existing",
        "true && probe -max ^2+1<0 2>existing",
        "true && probe -1 ^2+1<0 2>existing",
        "probe ^2*3<0 2>existing",
        "probe ^1e-2+1<0 2>existing",
        "probe ^(1+2)<0 2>existing",
        "probe ^max(1,2)<0 2>existing",
        "true && probe -1 [0]+ 2>0",
        "true && probe -1 [ 0 ] + 2>0",
        "true && probe -1 [0] + 2>0",
        "true && probe -1 [0] == 0",
        "probe + 2>foo +bar+baz + 1",
        "true && probe + 2>foo +bar+baz + 1",
        "false || probe + o>foo +bar+baz + 1",
        "true | probe + 2<foo +bar+baz + 1 2>existing",
        "probe + 2>foo -bar-baz + 1",
        "probe + 2>foo -bar+baz + 1",
        "probe + 2>foo +bar+baz",
        "probe + 2>foo+bar",
        "probe + 2>foo/bar + 1",
        "probe -1 [0]+1<0 2>existing",
        "true && probe -1 [0]+1<0 2>existing",
        "true && probe -E [0]+1<0 2>existing",
        "true && probe -i -1 [0]+1<0 2>existing",
        "true && probe [0]+1<0 2>existing",
        "true && probe (1+2)<0 2>existing",
        "true && probe -1 [0]-1<0 2>existing",
        "true && probe -1 [0]*2<0 2>existing",
        "true && probe -1 [0]/2<0 2>existing",
        "true && probe -1 [0]+n<0 2>existing",
        "true && probe -1 [0]+(1+2)<0 2>existing",
        "true && probe -1 ^[0-9]+1<0 2>existing",
        "true && probe -1 [0]+$n<0 2>existing",
        "true && probe -1 ^n[0]<0 2>existing",
        "probe +foo+bar<0 2>existing",
        "true && probe +foo+bar<0 2>existing",
        "false || probe +foo+bar<0 2>existing",
        "true | probe +foo+bar<0 2>existing",
        "probe +foo-bar<0 2>existing",
        "probe +foo*bar<0 2>existing",
        "probe +foo/bar<0 2>existing",
        "probe -foo+bar<0 2>existing",
        "probe /foo+bar<0 2>existing",
        "probe ^foo+bar<0 2>existing",
        "probe +foo<0 2>existing",
        "probe +foo +bar<0 2>existing",
        "probe -n +bar<0 2>existing",
        "probe+foo+bar<0 2>existing",
        "probe+foo<0 2>existing",
        "probe-foo+bar<0 2>existing",
        "probe +foo+bar+ 2>0",
        "probe +foo+bar+ o>0",
        "probe -E ^item[0-9]+1<0 2>existing",
        "probe -E ^n[0]<0 2>existing",
        "probe -E ^$n[0]<0 2>existing",
        "true && probe +1 -foo<0 2>existing",
        "true && probe +1 /foo<0 2>existing",
        "true && probe +foo -bar<0 2>existing",
        "true && probe +foo /bar<0 2>existing",
        "true && probe +1 -foo-bar<0 2>existing",
        "true && probe +1 /foo-bar<0 2>existing",
        "true && probe -1 /foo<0 2>existing",
        "true && probe +1 -- 2>0",
        "true && probe +1 -- 2<0 2>existing",
        "false || probe +1 -- o>0",
        "true && probe -E ^item-[0-9]+1<0 2>existing",
        "true && probe -E ^[0-9]+-1<0 2>existing",
        "true && probe -1 [0]-foo<0 2>existing",
        "true && probe -E ^item-n[0]<0 2>existing",
        "true && probe -max [0]<0 2>existing",
        "true && probe + 2>1+2 -foo",
        "false || probe + o>1+2 -foo",
        "true | probe + 2<1+2 -foo 2>existing",
        "true && probe + 2>1-2 -foo",
        "true && probe + 2>1*2 -foo",
        "true && probe + 2>n-1 -foo",
        "true && probe + 2>foo+bar -baz",
        "true && probe + 2>1+2 < foo",
        "true && probe + 2>foo+bar < foo",
        "true && probe -E ^[0-9]+:[0-9]+1<0 2>existing",
        "true && probe -E ^[0-9]+:n[0]<0 2>existing",
        "true && probe -E ^[0-9]+/2<0 2>existing",
        "true && probe -1 [0]+:[0-9]<0 2>existing",
        "true && probe -E ^[0-9]+n<0 2>existing",
        "true && probe -E ^[0-9]+$n<0 2>existing",
        "true && probe -E ^[0-9]+ms+1<0 2>existing",
        "true && probe -E ^[0-9]+ms+foo<0 2>existing",
        "true && probe -E ^[0-9]+n[0]<0 2>existing",
        "true && probe -E ^[0-9]+%2<0 2>existing",
        "true && probe -1 [0]+ms<0 2>existing",
        "true && probe -E ^[0-9]+[.][0-9]+1<0 2>existing",
        "true && probe -E ^[0-9]+[.]+1<0 2>existing",
        "true && probe -E ^[0-9]+[0]<0 2>existing",
        "true && probe -E ^[0-9]+[n]<0 2>existing",
        "true && probe -1 [0]+[.][0-9]<0 2>existing",
        "true && probe -max [n+1]<0 2>existing",
        "true && probe -max [1+2]<0 2>existing",
        "true && probe -1 [n+1]<0 2>existing",
        "true && probe -1 [1+2]<0 2>existing",
        "true && probe -max [n-1]<0 2>existing",
        "true && probe -max [2-1]<0 2>existing",
        "true && probe -max [1-2]<0 2>existing",
        "true && probe -max [1,2]<0 2>existing",
        "true && probe -max [1..2]<0 2>existing",
        "true && probe -max [$n]<0 2>existing",
        "true && probe -max [10]<0 2>existing",
        "true && probe -E ^[n+1]<0 2>existing",
        "true && probe -E ^([n+1])<0 2>existing",
        "true && probe -E ^([0-9]+[.])+1<0 2>existing",
        "true && probe -E ^([0-9]+[.])+n<0 2>existing",
        "true && probe -E ^[0-9]+(1+2)<0 2>existing",
        "true && probe -max [-1]<0 2>existing",
        "true && probe -max [1.5]<0 2>existing",
        "true && probe -max [0x10]<0 2>existing",
        "true && probe -1 [-1]<0 2>existing",
        "true && probe -max [.5]<0 2>existing",
        "true && probe -max [0o77]<0 2>existing",
        "true && probe -max [0b1010]<0 2>existing",
        "true && probe -max [1e2]<0 2>existing",
        "true && probe -max [1e-]<0 2>existing",
        "true && probe -max [1_000]<0 2>existing",
        "true && probe -max [-n]<0 2>existing",
        "true && probe -max [~1]<0 2>existing",
        "true && probe -max [-foo]<0 2>existing",
        "true && probe -max [foo.bar]<0 2>existing",
        "true && probe -E ^[-1]<0 2>existing",
        "true && probe -E ^([-1])<0 2>existing",
        "true && probe -max [argv[0]]<0 2>existing",
        "true && probe -max [1:3]<0 2>existing",
        "true && probe -1 [argv[0]]<0 2>existing",
        "true && probe -1 [1:3]<0 2>existing",
        "true && probe -max [n[0]]<0 2>existing",
        "true && probe -max [[0]]<0 2>existing",
        "true && probe -max [:3]<0 2>existing",
        "true && probe -max [1:]<0 2>existing",
        "true && probe -max [n:m]<0 2>existing",
        "true && probe -max [0-9:2]<0 2>existing",
        "true && probe -max [0-9::]<0 2>existing",
        "true && probe -max [:]<0 2>existing",
        "true && probe -max [::]<0 2>existing",
        "true && probe -1 [:]<0 2>existing",
        "true && probe -1 [::]<0 2>existing",
        "true && probe [:]<0 2>existing",
        "true && probe -E ^[:]<0 2>existing",
        "true && probe -E ^[::]<0 2>existing",
        "true && probe -max [::-1]<0 2>existing",
        "true && probe -max [::2]<0 2>existing",
        "true && probe -max [:][:]<0 2>existing",
        "true && probe -max ([:])<0 2>existing",
        "true && probe -max ([:][:])<0 2>existing",
        "true && probe -1 [:][:]<0 2>existing",
        "true && probe -1 ([:])<0 2>existing",
        "true && probe -E ^[:][:]<0 2>existing",
        "true && probe -E ^([:])<0 2>existing",
        "true && probe -E ^[0-9]+[:]<0 2>existing",
        "true && probe -E ^[0-9]+[:][:]<0 2>existing",
        "true && probe -max [^n+1]<0 2>existing",
        "true && probe -max [^1:3]<0 2>existing",
        "true && probe -max [a-b]<0 2>existing",
        "true && probe -max [0-9+1]<0 2>existing",
        "true && probe -max [0-9,1]<0 2>existing",
        "true && probe -max ['key']<0 2>existing",
        "true && probe -E ^[argv[0]]<0 2>existing",
        "true && probe -E ^[1:3]<0 2>existing",
        "true && probe -E ^([1:3])<0 2>existing",
        "true && probe -E ^(1)+1<0 2>existing",
        "true && probe -E ^(n)+1<0 2>existing",
        "true && probe -E ^(1)+ 2>0",
        "true && probe -E ^(-1)<0 2>existing",
        "true && probe -E ^/2<0 2>existing",
        "true && probe +1+<0 2>existing",
        "true && probe +1-<0 2>existing",
        "true && probe +1/<0 2>existing",
        "true && probe +1%<0 2>existing",
        "true && probe +1^<0 2>existing",
        "true && probe +1 + <0 2>existing",
        "true && probe +1 - <0 2>existing",
        "true && probe +1+2+<0 2>existing",
        "true && probe+1+<0 2>existing",
        "true && probe +(1+2)+<0 2>existing",
        "true && probe +n+<0 2>existing",
        "true && probe +foo+<0 2>existing",
        "true && probe -1+<0 2>existing",
        "true && probe -1 - <0 2>existing",
        "true && probe ++<0 2>existing",
        "true && probe +-<0 2>existing",
        "true && probe + +<0 2>existing",
        "true && probe - -<0 2>existing",
        "true && probe -1 [0]+<0 2>existing",
        "true && probe +1 (<0 2>existing",
        "true && probe -E ^[123]+1<0 2>existing",
        "true && probe -E ^[A]+1<0 2>existing",
        "true && probe +1 /2/<0 2>existing",
        "true && probe +1 /2/3/<0 2>existing",
        "true && probe +1 /n/<0 2>existing",
        "true && probe +1 /n/2/<0 2>existing",
        "true && probe +1 /1+2/<0 2>existing",
        "true && probe +1 /tmp/<0 2>existing",
        "true && probe +1 /foo/<0 2>existing",
        "true && probe +1 /foo/2/<0 2>existing",
        "true && probe -1 /2/<0 2>existing",
        "true && probe -1 /2/3/<0 2>existing",
        "true && probe -1 /n/<0 2>existing",
        "true && probe /2/<0 2>existing",
        "true && probe /2/3/<0 2>existing",
        "true && probe/1/<0 2>existing",
        "true && probe/2/3/<0 2>existing",
        "true && probe/n/<0 2>existing",
        "true && probe -n [0]<0 2>existing",
        "true && probe -n [n]<0 2>existing",
        "true && probe -n [n+1]<0 2>existing",
        "true && probe -n [0]+1<0 2>existing",
        "true && probe -E -n<0 2>existing",
        "true && probe -E -n [0]<0 2>existing",
        "true && probe -E ^[0]+<0 2>existing",
        "true && probe -E ^[n]+<0 2>existing",
        "true && probe -1 [A]+<0 2>existing",
        "true && probe -1 /count/ 2>0",
        "true && probe -1 /count/<0 2>existing",
        "true && probe -1 /count/ o>0",
        "true && probe -1 /count/2/ 2>0",
        "true && probe +1 /count/ 2>0",
        "true && probe /count/ 2>0",
        "true && probe /count/<0 2>existing",
        "true && probe -E -1 /count/ 2>0",
        "true && probe -n /count/ 2>0",
        "true && probe -1 /n/ 2>0",
        "true && probe -E ^[0]+ 2>0",
        "true && probe -E ^[n]+ 2>0",
        "true && probe -E ^[A]+ + 2>0",
        "true && probe +<0 2>existing",
        "true && probe + <0 2>existing",
        "true && probe *<0 2>existing",
        "true && probe /<0 2>existing",
        "true && probe %<0 2>existing",
        "true && probe ^<0 2>existing",
        "true && probe -E ^[A-Z]+:foo+1<0 2>existing",
        "true && probe -E ^[A-Z]+:foo+n<0 2>existing",
        "true && probe -E ^[A-Z]+:2+<0 2>existing",
        "true && probe -E ^[A-Z]+:n+<0 2>existing",
        "true && probe -E ^[A-Z]+:foo+ + 2>0",
        "true && probe -1 ^2<0 2>existing",
        "true && probe -1 ^123<0 2>existing",
        "true && probe -1 ^n<0 2>existing",
        "true && probe -1 ^$n<0 2>existing",
        "true && probe -1 ^1.5<0 2>existing",
        "true && probe -1 ^0x10<0 2>existing",
        "true && probe -1 ^~1<0 2>existing",
        "true && probe -1 ^!1<0 2>existing",
        "true && probe -E -1 ^2<0 2>existing",
        "true && probe -n ^2<0 2>existing",
        "true && probe -E -n ^2<0 2>existing",
        "true && probe -1 ^foo+ 2>0",
        "true && probe ^foo+ 2>0",
        "true && probe ^foo* 2>0",
        "true && probe +1 mod 2>0",
        "true && probe +1 and 2>0",
        "false || probe +1 or 2>0",
        "true | probe +1 not 2>0",
        "true && probe +1 ? 2 : 2>0",
        "true && probe +1 ? 2 : 3 <0 2>existing",
        "true && probe +1 foo == 0",
        "true && probe +1 foo==0",
        "true && probe +1 foo!=0",
        "true && probe ^1.+ 2>0",
        "true && probe ^n.+ 2>0",
        "true && probe -1 ^1e<0 2>existing",
        "true && probe -1 ^1E<0 2>existing",
        "true && probe -1 ^1.5e<0 2>existing",
        "true && probe +1e<0 2>existing",
        "true && probe -n ^1e<0 2>existing",
        "true && probe -E -1 ^1e<0 2>existing",
        "true && probe -max [1e]<0 2>existing",
        "true && probe -E ^[A-Z]+123<0 2>existing",
        "true && probe -E ^[A-Z]+1+2$<0 2>existing",
        "true && probe ^2+1$<0 2>existing",
        "true && probe ^n+1$<0 2>existing",
        "true && probe ^2+n$<0 2>existing",
        "true && probe -1 ^2+1$<0 2>existing",
        "true && probe +2+1$<0 2>existing",
        "true && probe -E ^[A-Z]+1-2$<0 2>existing",
        "true && probe -E ^[A-Z]+1-n$<0 2>existing",
        "true && probe -E ^[A-Z]+123abc<0 2>existing",
        "true && probe + 2>0+1$",
        "true && probe + 2>0$",
        "true && probe + 2>n$",
        "true && probe + 2>0-1$",
        "true && probe + 2>foo+1$",
        "true && probe + 2>0+1$ + 2",
        "true && probe + o>0+1$",
        "true && probe + 2<0+1$ 2>existing",
        "true && probe -E ^[A-Z]+123abc+[0-9]+<0 2>existing",
        "true && probe ^foo+bar[0]<0 2>existing",
        "true && probe ^foo+n[0-9]<0 2>existing",
        "true && probe ^foo+argv[0-9]<0 2>existing",
        "true && probe ^2+bar[0-9]+<0 2>existing",
        "true && probe ^n+bar[0-9]+<0 2>existing",
        "true && probe ^2+bar$<0 2>existing",
        "true && probe ^n+bar$<0 2>existing",
        "true && probe ^foo+n$<0 2>existing",
        "true && probe ^foo+bar[0-9]+1<0 2>existing",
        "true && probe -E ^2-[0]<0 2>existing",
        "true && probe -E ^2-1[0]<0 2>existing",
        "true && probe -E ^2-n[0-9]<0 2>existing",
        "true && probe -E ^2-argv[0-9]<0 2>existing",
        "true && probe -E ^2-1+[0-9]<0 2>existing",
        "true && probe -E ^2-[0-9]+1<0 2>existing",
        "true && probe -E ^2-[0-9]+-1<0 2>existing",
        "true && probe -E ^2026-[0-9][0-9]-[0-9][0-9]$ + 2>0",
        "true && probe +1 /2/3$<0 2>existing",
        "true && probe +1 /2/3/$<0 2>existing",
        "true && probe +1 /n/2$<0 2>existing",
        "true && probe +1 /2/n$<0 2>existing",
        "true && probe +1 /1+2/3$<0 2>existing",
        "true && probe -1 /2/3$<0 2>existing",
        "true && probe /2/3$<0 2>existing",
        "true && probe/2/3$<0 2>existing",
        "true && probe + 2>foo /2/3$",
        "true && probe -E ^2-1$<0 2>existing",
        "true && probe -E ^2/3$<0 2>existing",
        "true && probe -E ^1-2-3$<0 2>existing",
        "true && probe -E ^2026-12-31<0 2>existing",
        "true && probe -E ^2026-12-31$ + 2>0",
        "true && probe -E ^ERROR-n$<0 2>existing",
        "true && probe -E ^ERROR-404-n$<0 2>existing",
        "true && probe -E ^ERROR-404<0 2>existing",
        "true && probe -E ^ERROR-404$ + 2>0",
        "true && probe -E ^release-2026-12-31$ + 2>0",
        "true && probe -E ^foo%2$<0 2>existing",
        "true && probe -E ^2/$<0 2>existing",
        "true && probe -E ^2/3/$<0 2>existing",
        "true && probe -E ^n/$<0 2>existing",
        "true && probe -E ^/2/$<0 2>existing",
        "true && probe -E ^/2/3/$<0 2>existing",
        "true && probe -E ^/n/$<0 2>existing",
        "true && probe -E ^/2/<0 2>existing",
        "true && probe -E ^/2/3/<0 2>existing",
        "true && probe -E ^/n/<0 2>existing",
        "true && probe -E ^/api/[0-9]+1/<0 2>existing",
        "true && probe -E ^-1$<0 2>existing",
        "true && probe -E ^-n$<0 2>existing",
        "true && probe -E ^-$<0 2>existing",
        "true && probe -E ^--$<0 2>existing",
        "true && probe -E ^/api/[0-9]+/$ + 2>0",
        "true && probe +1 --n-2<0 2>existing",
        "true && probe +1 --n-n<0 2>existing",
        "true && probe +1 --n-1-2<0 2>existing",
        "true && probe +1 --n--2<0 2>existing",
        "true && probe -1 --n-2<0 2>existing",
        "true && probe --n-2<0 2>existing",
        "true && probe --n-n<0 2>existing",
        "true && probe -E ^max(1,2)+$<0 2>existing",
        "true && probe -E ^max(a,b)+$<0 2>existing",
        "true && probe -E ^max(n)+$<0 2>existing",
        "true && probe -E ^max.get(bar)+$<0 2>existing",
        "true && probe -E ^n(bar)+$<0 2>existing",
        "true && probe -E ^foo(bar)<0 2>existing",
        "true && probe -E ^foo(bar)+$ + 2>0",
        "true && probe +1 --n-1e-_2<0 2>existing",
        "true && probe +1 --n-1e-2<0 2>existing",
        "true && probe -1 --n-1e-_2<0 2>existing",
        "true && probe --n-1e-_2<0 2>existing",
        "true && probe -E ^item--$<0 2>existing",
        "true && probe -E ^2--1$<0 2>existing",
        "true && probe -E ^10--20$<0 2>existing",
        "true && probe -E ^[0-9]+--1$<0 2>existing",
        "true && probe -E ^item--[0]<0 2>existing",
        "true && probe -E ^item--[0-9]+$ + 2>0",
        "true && probe -E ^10//20$<0 2>existing",
        "true && probe -E ^10///20$<0 2>existing",
        "true && probe -E ^2026//12//31$<0 2>existing",
        "true && probe -E ^2026/12//31$<0 2>existing",
        "true && probe -E ^10//[0-9]<0 2>existing",
        "true && probe -E ^10--[0-9]<0 2>existing",
        "true && probe -E ^/10/20$<0 2>existing",
        "true && probe -E ^/10$<0 2>existing",
        "true && probe -E ^/n$<0 2>existing",
        "true && probe -E ^~1$<0 2>existing",
        "true && probe -E ^!1$<0 2>existing",
        "true && probe -E ^@pin$<0 2>existing",
        "true && probe -E ^foo+@pin$<0 2>existing",
        "true && probe -E ^user@example[.]org$ + 2>0",
        "true && probe +1 ^user@example[.]org$<0 2>existing",
        "true && probe -E ^10--[0-9]$<0 2>existing",
        "true && probe -E ^10---[0-9]$<0 2>existing",
        "true && probe -E ^10--[0-9]+$<0 2>existing",
        "true && probe -E ^10--a$<0 2>existing",
        "true && probe -E ^10//[0-9]$<0 2>existing",
        "true && probe -E ^a+10+-20$<0 2>existing",
        "true && probe -E ^a+10-20$<0 2>existing",
        "true && probe -E ^[A-Z]+10-20$<0 2>existing",
        "true && probe -E ^[n]$<0 2>existing",
        "true && probe -E ^[n]+$<0 2>existing",
        "true && probe -E ^item[n]$<0 2>existing",
        "true && probe -E ^[0-9]+[n]$<0 2>existing",
        "true && probe -E ^item[-foo][0-9]+$<0 2>existing",
        "true && probe -E ^item[-n][0-9]+$<0 2>existing",
        "true && probe -E ^item[-_][0-9]+$ + 2>0",
        "true && probe +1 ^item[-_][0-9]+$<0 2>existing",
        "true && probe -E ^[@pin]$<0 2>existing",
        "true && probe -E ^user[@pin]$<0 2>existing",
        "true && probe -E ^[^@pin]$<0 2>existing",
        "true && probe -E ^[@@]$<0 2>existing",
        "true && probe -E ^item[_][0-9]+$ + 2>0",
        "true && probe +1 ^item[_][0-9]+$<0 2>existing",
        "true && probe -E ^user[@]example[.]org$ + 2>0",
        "true && probe +1 ^user[@]example[.]org$<0 2>existing",
        "true && probe -E ^[:]$<0 2>existing",
        "true && probe -E ^[:][a-z]+$<0 2>existing",
        "true && probe -E ^key[:]<0 2>existing",
        "true && probe -E ^key[:]$<0 2>existing",
        "true && probe -E ^key[:][:][a-z]+$<0 2>existing",
        "true && probe -E ^key[:]-1$<0 2>existing",
        "true && probe -E ^key[:]+1$<0 2>existing",
        "true && probe -E ^n[:][a-z]+$<0 2>existing",
        "true && probe -max [(1)]<0 2>existing",
        "true && probe -max [f()]<0 2>existing",
        "true && probe -max [()]<0 2>existing",
        "true && probe -max [a-z()]<0 2>existing",
        "true && probe -E ^item[(1)][0-9]+$<0 2>existing",
        "true && probe -E ^item[(a-z)][0-9]+$<0 2>existing",
        "true && probe -E ^(foo[(]bar)[n]$<0 2>existing",
        "true && probe -E ^item[(][0-9]+[)]$ + 2>0",
        "true && probe +1 ^item[(][0-9]+[)]$<0 2>existing",
        "true && probe -E ^key[:][a-z]+$ + 2>0",
        "true && probe +1 ^key[:][a-z]+$<0 2>existing",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        for name in [
            "probe",
            "probe+(1+2)+",
            "probe+(1+2)",
            "probe+1+",
            "probe+foo+bar",
            "probe+foo",
            "probe-foo+bar",
            "1+(2+3)+",
            "1+(2+3)",
        ] {
            let path = dir.join(name);
            fs::write(&path, "#!/bin/sh\nprintf called > invoked\n").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let source = format!(
            "let count = 2\nlet n = 3\nlet o = 2\nprintf before > earlier\nif {condition} {{\n}}\nprintf after > later\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        let files = [
            ("0", b"zero\0\xfe\n"),
            ("+-", b"ops1\0\xf8\n"),
            ("(1+2)+", b"grp1\0\xfd\n"),
            ("(1+2)", b"grp2\0\xfc\n"),
            ("(", b"open\0\xfb\n"),
            ("1^2+", b"xorr\0\xfa\n"),
            ("~1", b"bnot\0\xf9\n"),
            ("max", b"call\0\xf7\n"),
            ("arr", b"idx1\0\xf6\n"),
            ("max.get", b"mget\0\xf5\n"),
            ("foo", b"fooo\0\xf4\n"),
            ("foo+", b"foop\0\xf3\n"),
            ("0+1$", b"rhsd\0\xf2\n"),
            ("0$", b"rhs0\0\xf1\n"),
            ("n$", b"rhsn\0\xf0\n"),
            ("0-1$", b"rhsm\0\xef\n"),
            ("foo+1$", b"rhsf\0\xee\n"),
            ("foo-", b"foom\0\xf2\n"),
            ("foo*", b"foos\0\xf1\n"),
            ("foo+1", b"foo1\0\xf0\n"),
            ("1+foo", b"1foo\0\xef\n"),
            ("foo+bar+", b"fbar\0\xee\n"),
            ("foo+bar", b"fba2\0\xe9\n"),
            ("1+2", b"add2\0\xe8\n"),
            ("1-2", b"sub2\0\xe7\n"),
            ("1*2", b"mul2\0\xe6\n"),
            ("n-1", b"nsub\0\xe5\n"),
            ("0==1", b"eq01\0\xed\n"),
            ("0!=1", b"ne01\0\xec\n"),
            ("foo==1", b"feq1\0\xeb\n"),
            ("foo!=1", b"fne1\0\xea\n"),
            ("existing", b"keep\0\xff\n"),
        ];
        for (name, bytes) in files {
            fs::write(dir.join(name), bytes).unwrap();
        }
        for check in [true, false] {
            let out = run(dir, check);
            let label = format!("{source} check={check}: {out:?}");
            assert_eq!(out.status.code(), Some(2), "{label}");
            for marker in ["earlier", "invoked", "later"] {
                assert!(!dir.join(marker).exists(), "{label} created {marker}");
            }
            for (name, bytes) in files {
                assert_eq!(
                    fs::read(dir.join(name)).unwrap(),
                    bytes.as_slice(),
                    "{label}: {name}"
                );
            }
        }
    }

    for (condition, expected, target) in [
        ("probe '+(1+2)+' 2>>0", ":hit", "zeroerr"),
        ("cat 0 | probe '+(1+2)'", "+(1+2):zero:hit", "zero"),
        ("./probe +(1+2)+ 2>>0", ":hit", "zeroerr"),
        ("cat '0' | probe +(1+2)", "+(1+2):zero:hit", "zero"),
        ("cat ./0 | probe + 2", "+ 2:zero:hit", "zero"),
        (r"cat 0 | probe -\(1+2\)", "-(1+2):zero:hit", "zero"),
        ("cat 0 | probe )", "):zero:hit", "zero"),
        ("cat 0 | probe --", "--:zero:hit", "zero"),
        ("probe /tmp/ 2>>0", ":hit", "zeroerr"),
        ("cat 0 | probe //tmp", "//tmp:zero:hit", "zero"),
        ("probe '+1' '+-' 2>>0", ":hit", "zeroerr"),
        ("cat 0 | probe --n", "--n:zero:hit", "zero"),
        ("cat 0 | probe --foo-bar", "--foo-bar:zero:hit", "zero"),
        ("probe +1 --flag 2>>0", ":hit", "zeroerr"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let probe = dir.join("probe");
        fs::write(
            &probe,
            "#!/bin/sh\nif [ \"$1\" = '+(1+2)+' ] || [ \"$1\" = '/tmp/' ] || [ \"$1\" = '+1' ]; then printf err >&2; else printf '%s:' \"$*\"; cat; fi\n",
        )
        .unwrap();
        fs::set_permissions(probe, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("0"), "zero").unwrap();
        let source = format!("if {condition} {{\nprintf :hit\n}}\n");
        fs::write(dir.join("test.rush"), &source).unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{source}: {checked:?}");
        assert_eq!(fs::read(dir.join("0")).unwrap(), b"zero", "{source}");
        let out = run(dir, false);
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(out.stdout, expected.as_bytes(), "{source}");
        assert_eq!(
            fs::read(dir.join("0")).unwrap(),
            target.as_bytes(),
            "{source}"
        );
    }

    for (condition, expected) in [
        ("grep -1 'needle' < $input", "alpha\nneedle\nomega\n:hit"),
        ("grep -1 needle < $input", "alpha\nneedle\nomega\n:hit"),
        ("grep -1 -i 'NEEDLE' < $input", "alpha\nneedle\nomega\n:hit"),
        (
            "grep -1 --ignore-case 'NEEDLE' < $input",
            "alpha\nneedle\nomega\n:hit",
        ),
        ("grep -1 -- 'needle' < $input", "alpha\nneedle\nomega\n:hit"),
        ("grep -1 'needle' < 0", "alpha\nneedle\nomega\n:hit"),
        ("grep -1 '(needle)' < $input", ""),
        ("head -2 file < $input", "alpha\nneedle\n:hit"),
        ("tail +2 file < $input", "needle\nomega\n:hit"),
        (
            "grep -1 /usr/local/bin < $paths",
            "head\n/usr/local/bin\n/tmp/2026/file\n:hit",
        ),
        (
            "grep -1 /tmp/2026/file < $paths",
            "/usr/local/bin\n/tmp/2026/file\n/usr/local/n\n:hit",
        ),
        (
            "grep -1 /usr/local/n < $paths",
            "/tmp/2026/file\n/usr/local/n\n/tmp/foo-1\n:hit",
        ),
        (
            "grep -1 /tmp/foo-1 < $paths",
            "/usr/local/n\n/tmp/foo-1\n/my-dir/2026/file\n:hit",
        ),
        (
            "grep -1 /my-dir/2026/file < $paths",
            "/tmp/foo-1\n/my-dir/2026/file\n/tmp\n:hit",
        ),
        ("grep -E [[:digit:]] < $digits", "item42\nnum01\n:hit"),
        (
            "grep -1 -E [[:digit:]] < $digits",
            "alpha\nitem42\na+b\nnum01\nomega\n:hit",
        ),
        ("grep -e [0-9] < $digits", "item42\nnum01\n:hit"),
        ("grep -i [0-9] < $digits", "item42\nnum01\n:hit"),
        ("grep -E [+-] < $digits", "a+b\n:hit"),
        ("grep -E [01] < $digits", "num01\n:hit"),
        ("grep -1 -E [+-] < $digits", "item42\na+b\nnum01\n:hit"),
        ("grep -1 -E [01] < $digits", "a+b\nnum01\nomega\n:hit"),
        ("grep -E ^[0-9] < $anchored", "123\n:hit"),
        ("grep -1 -E ^[0-9] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -E ^[[:digit:]] < $anchored", "123\n:hit"),
        ("grep -E ^[+-] < $anchored", "+sign\n:hit"),
        ("grep -E ^123 < $anchored", "123\n:hit"),
        ("grep -E ^[0-9]+$ < $anchored", "123\n:hit"),
        ("grep -E ^$ < $anchored", "\n:hit"),
        ("grep ^[0-9] < $anchored", "123\n:hit"),
        ("grep ^123 < $anchored", "123\n:hit"),
        ("grep ^[[:digit:]] < $anchored", "123\n:hit"),
        ("grep ^[+-] < $anchored", "+sign\n:hit"),
        ("grep ^$ < $anchored", "\n:hit"),
        ("grep -1 ^[0-9] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -1 [0-9] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -1 [[:digit:]] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -1 [01] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -1 [+-] < $anchored", "123\n+sign\n\n:hit"),
        ("grep -1 ^123$ < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -1 '^123' < $anchored", "alpha\n123\n+sign\n:hit"),
        (
            "grep -1 ^[[:digit:]] < $anchored",
            "alpha\n123\n+sign\n:hit",
        ),
        ("grep -1 ^[+-] < $anchored", "123\n+sign\n\n:hit"),
        ("grep -1 ^$ < $anchored", "+sign\n\nomega\n:hit"),
        ("grep [0-9] < $anchored", "123\n:hit"),
        ("grep -i -1 [0-9] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -E -1 ^[0-9] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -E -i -1 [0-9] < $anchored", "alpha\n123\n+sign\n:hit"),
        (
            "grep -i -1 -E ^[0-9] < $anchored",
            "alpha\n123\n+sign\n:hit",
        ),
        (
            "grep -E -1 [[:digit:]] < $anchored",
            "alpha\n123\n+sign\n:hit",
        ),
        ("grep -E -1 [01] < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -E -1 [+-] < $anchored", "123\n+sign\n\n:hit"),
        ("grep -E -1 ^123$ < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -E -1 '^123' < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -E -1 ^[0-9]+$ < $anchored", "alpha\n123\n+sign\n:hit"),
        ("grep -E ^item[0-9] < $digits", "item42\n:hit"),
        ("grep ^item[0-9] < $digits", "item42\n:hit"),
        ("grep -1 ^item[0-9] < $digits", "alpha\nitem42\na+b\n:hit"),
        (
            "grep -i -1 ^item[0-9] < $digits",
            "alpha\nitem42\na+b\n:hit",
        ),
        (
            "grep -E -1 ^item[0-9] < $digits",
            "alpha\nitem42\na+b\n:hit",
        ),
        (
            "grep -1 -E ^item[0-9] < $digits",
            "alpha\nitem42\na+b\n:hit",
        ),
        ("grep -E ^item[0-9]+$ < $digits", "item42\n:hit"),
        ("grep -E ^item[[:digit:]] < $digits", "item42\n:hit"),
        ("grep -E ^num[01] < $digits", "num01\n:hit"),
        ("grep -E ^item-[0-9]+$ < $hyphen", "item-42\n:hit"),
        ("grep ^item-[0-9] < $hyphen", "item-42\n:hit"),
        (
            "grep -1 ^item-[0-9] < $hyphen",
            "alpha\nitem-42\nfoo-bar-9\n:hit",
        ),
        (
            "grep -i -1 ^item-[0-9] < $hyphen",
            "alpha\nitem-42\nfoo-bar-9\n:hit",
        ),
        (
            "grep -E -1 ^item-[0-9]+$ < $hyphen",
            "alpha\nitem-42\nfoo-bar-9\n:hit",
        ),
        (
            "grep -1 -E ^item-[0-9]+$ < $hyphen",
            "alpha\nitem-42\nfoo-bar-9\n:hit",
        ),
        ("grep -E ^foo-bar-[0-9]+$ < $hyphen", "foo-bar-9\n:hit"),
        ("grep -E ^item-foo[0-9]+$ < $hyphen", "item-foo7\n:hit"),
        ("grep -E ^[0-9]-[0-9]+$ < $hyphen", "1-23\n:hit"),
        ("grep -E ^[0-9]+-[a-z]+$ < $hyphen", "99-abc\n:hit"),
        ("grep -E [0-9]-[0-9] < $hyphen", "1-23\n:hit"),
        ("grep -E ^item-[[:digit:]]+$ < $hyphen", "item-42\n:hit"),
        ("grep -E ^[0-9]+:[0-9]+$ < $quant", "12:34\n:hit"),
        (
            "grep -1 -E ^[0-9]+:[0-9]+$ < $quant",
            "alpha\n12:34\n01:02:03\n:hit",
        ),
        (
            "grep -E -1 ^[0-9]+:[0-9]+$ < $quant",
            "alpha\n12:34\n01:02:03\n:hit",
        ),
        ("grep -E ^[0-9]+:[0-9]+:[0-9]+$ < $quant", "01:02:03\n:hit"),
        ("grep -E ^[a-z]+:[0-9]+$ < $quant", "port:8080\n:hit"),
        (
            r"grep -E ^[0-9]+\.[0-9]+$ < $quant",
            "12:34\n3.14\n12/31\n:hit",
        ),
        ("grep -E ^[a-z]+_[0-9]+$ < $quant", "key_42\n:hit"),
        ("grep -E ^[a-z]+=[0-9]+$ < $quant", "num=7\n:hit"),
        ("grep -E ^[a-z]+[0-9]+$ < $quant", "abc123\n:hit"),
        ("grep -E ^[0-9]+/[0-9]+$ < $quant", "12/31\n:hit"),
        ("grep -E ^[0-9]+: < $quant", "12:34\n01:02:03\n:hit"),
        ("grep -E ^foo:[0-9]+:[a-z]+$ < $quant", "foo:99:bar\n:hit"),
        ("grep -E ^[0-9]+ms$ < $units", "123ms\n:hit"),
        (
            "grep -1 -E ^[0-9]+ms$ < $units",
            "alpha\n123ms\nitem45ms\n:hit",
        ),
        (
            "grep -E -1 ^[0-9]+ms$ < $units",
            "alpha\n123ms\nitem45ms\n:hit",
        ),
        (
            "grep -E ^[0-9]+ms < $units",
            "123ms\n10ms-2s\n5ms:40us\n:hit",
        ),
        ("grep -E [0-9]+ms$ < $units", "123ms\nitem45ms\n:hit"),
        ("grep -E ^item[0-9]+ms$ < $units", "item45ms\n:hit"),
        ("grep -E ^[a-z]+ing$ < $units", "running\n:hit"),
        ("grep -E ^[0-9]+ms-[0-9]+s$ < $units", "10ms-2s\n:hit"),
        ("grep -E ^[0-9]+ms:[0-9]+us$ < $units", "5ms:40us\n:hit"),
        ("grep -E ^v[0-9]+rc[0-9]+$ < $units", "v2rc1\n:hit"),
        ("grep -E ^[0-9]+%$ < $units", "99%\n:hit"),
        ("grep -E ^[0-9]+[.][0-9]+$ < $punct", "3.14\n:hit"),
        (
            "grep -1 -E ^[0-9]+[.][0-9]+$ < $punct",
            "alpha\n3.14\n1.2.3\n:hit",
        ),
        (
            "grep -E -1 ^[0-9]+[.][0-9]+$ < $punct",
            "alpha\n3.14\n1.2.3\n:hit",
        ),
        ("grep -E ^[0-9]+[-][0-9]+$ < $punct", "10-20\n:hit"),
        ("grep -E ^[0-9]+[+][0-9]+$ < $punct", "1+2\n:hit"),
        ("grep -E ^[0-9]+[:][0-9]+$ < $punct", "12:34\n:hit"),
        ("grep -E ^[0-9]+[/][0-9]+$ < $punct", "12/31\n:hit"),
        ("grep -E ^[0-9]+[.][0-9]+[.][0-9]+$ < $punct", "1.2.3\n:hit"),
        ("grep -E [.] < $punct", "3.14\n1.2.3\n4.5ms\n:hit"),
        ("grep -E [-] < $punct", "10-20\n2026-12-31\n:hit"),
        ("grep -E ^[0-9]+[.][0-9]+ms$ < $punct", "4.5ms\n:hit"),
        (
            "grep -E ^([0-9]+[.])+[0-9]+$ < $groups",
            "1.2.3\n192.168.0.1\n:hit",
        ),
        (
            "grep -1 -E ^([0-9]+[.])+[0-9]+$ < $groups",
            "alpha\n1.2.3\n192.168.0.1\nfoo-bar-9\n:hit",
        ),
        (
            "grep -E -1 ^([0-9]+[.])+[0-9]+$ < $groups",
            "alpha\n1.2.3\n192.168.0.1\nfoo-bar-9\n:hit",
        ),
        (
            "grep -E ^([0-9]+[.]){3}[0-9]+$ < $groups",
            "192.168.0.1\n:hit",
        ),
        ("grep -E ^([a-z]+-)+[0-9]+$ < $groups", "foo-bar-9\n:hit"),
        ("grep -E ^([a-z]+/)+[a-z]+$ < $groups", "a/b/c\n:hit"),
        (
            "grep -E ^([a-z0-9]+[.])+[a-z]+$ < $groups",
            "host1.example.com\n1.2.ms\n:hit",
        ),
        ("grep -E ^([0-9]+[.])+ms$ < $groups", "1.2.ms\n:hit"),
        (
            "grep -E ^[0-9]+([.][0-9]+)+$ < $groups",
            "1.2.3\n192.168.0.1\n:hit",
        ),
        (
            "grep -E ([0-9]+[.])+[0-9]+$ < $groups",
            "1.2.3\n192.168.0.1\n:hit",
        ),
        ("grep -E ^item([0-9]+)$ < $groups", "item42\n:hit"),
        ("grep -E ^[0-9]+[.,][0-9]+$ < $comma", "3.14\n2,5\n:hit"),
        (
            "grep -1 -E ^[0-9]+[.,][0-9]+$ < $comma",
            "alpha\n3.14\n2,5\n1.2,3\n:hit",
        ),
        (
            "grep -E -1 ^[0-9]+[.,][0-9]+$ < $comma",
            "alpha\n3.14\n2,5\n1.2,3\n:hit",
        ),
        (
            "grep -E ^([0-9]+[.,])+[0-9]+$ < $comma",
            "3.14\n2,5\n1.2,3\n:hit",
        ),
        ("grep -E [.,] < $comma", "3.14\n2,5\n1.2,3\na_1.b-2\n:hit"),
        ("grep -E [,] < $comma", "2,5\n1.2,3\n:hit"),
        ("grep -E ^[^:]+:[^:]+$ < $comma", "key:val\n:hit"),
        ("grep -E ^[+-][0-9]+$ < $comma", "+42\n-7\n:hit"),
        ("grep -E ^[-0-9]+$ < $comma", "-7\n:hit"),
        (
            "grep -E ^[a-z0-9._-]+$ < $comma",
            "alpha\n3.14\n-7\na_1.b-2\nomega\n:hit",
        ),
        ("grep -E ^[0-9.,]+$ < $nested", "3,14\n:hit"),
        ("grep -E ^[0-9.+-]+$ < $nested", "+1.5\n1+2\n:hit"),
        (
            "grep -E ^[A-Za-z0-9+/=]+$ < $nested",
            "alpha\nYWJj+/=\n12ms\n1+2\n/usr/local/bin\nfoo/99\nabab\nomega\n:hit",
        ),
        ("grep -E ^.+:[0-9]+$ < $nested", "host:8080\n:hit"),
        ("grep -E ^.+-[0-9]+$ < $nested", "item-42\nfoo-foo-7\n:hit"),
        ("grep -E ^.+ms$ < $nested", "12ms\n:hit"),
        (r"grep -E ^[0-9]+\\+[0-9]+$ < $nested", "1+2\n:hit"),
        (
            "grep -E ^[a-z0-9]+(-[a-z0-9]+)+$ < $nested",
            "item-42\nfoo-bar-baz\nfoo-foo-7\n:hit",
        ),
        ("grep -E ^(/[a-z0-9]+)+$ < $nested", "/usr/local/bin\n:hit"),
        (
            "grep -E ^/usr/local/[a-z]+$ < $nested",
            "/usr/local/bin\n:hit",
        ),
        ("grep -E ^foo/[0-9]+$ < $nested", "foo/99\n:hit"),
        (
            "grep -E ^https://[a-z]+$ < $nested",
            "https://example\n:hit",
        ),
        ("grep -E ^(ab)+$ < $nested", "abab\n:hit"),
        ("grep -E ^(foo-)+[0-9]+$ < $nested", "foo-foo-7\n:hit"),
        ("grep -E ^(ab){2}$ < $nested", "abab\n:hit"),
        ("grep -E ^[0-9:]+$ < $colons", "12:34:56\n:hit"),
        (
            "grep -1 -E ^[0-9:]+$ < $colons",
            "alpha\n12:34:56\nfe80::1\n:hit",
        ),
        (
            "grep -E -1 ^[0-9:]+$ < $colons",
            "alpha\n12:34:56\nfe80::1\n:hit",
        ),
        (
            "grep -E ^[0-9a-fA-F:]+$ < $colons",
            "12:34:56\nfe80::1\n:hit",
        ),
        (
            "grep -E ^[0-9:.-]+$ < $colons",
            "12:34:56\n2026-12-31.12:34\n:hit",
        ),
        (
            "grep -E ^[A-Za-z0-9:/._-]+$ < $colons",
            "alpha\n12:34:56\nfe80::1\n2026-12-31.12:34\nhttps://ex.io/a_1\nkey:val\nomega\n:hit",
        ),
        ("grep -E ^[0-1]+$ < $neg", "0101\n:hit"),
        ("grep -1 -E ^[0-1]+$ < $neg", "alpha\n0101\n1221\n:hit"),
        ("grep -E [0-1] < $neg", "0101\n1221\n12:34\n:hit"),
        ("grep -E ^[1-2]+$ < $neg", "1221\n:hit"),
        ("grep -E ^[a-b]+$ < $neg", "abba\n:hit"),
        (
            "grep -E ^[^0]+$ < $neg",
            "alpha\n1221\nabba\n12:34\nnnn\nomega\n:hit",
        ),
        ("grep -E ^[^1]+$ < $neg", "alpha\nabba\nnnn\nomega\n:hit"),
        (
            "grep -E ^[^n]+$ < $neg",
            "alpha\n0101\n1221\nabba\n12:34\nomega\n:hit",
        ),
        (
            "grep -E [^0] < $neg",
            "alpha\n0101\n1221\nabba\n12:34\nnnn\nomega\n:hit",
        ),
        ("grep -E ^[123]+$ < $pend", "123\n2\n:hit"),
        (
            "grep -1 -E ^[123]+$ < $pend",
            "alpha\n123\nA\n--\n0\n2\nomega\n:hit",
        ),
        ("grep -E ^[A]$ < $pend", "A\n:hit"),
        ("grep -1 -E ^[A]$ < $pend", "123\nA\nAAA\n:hit"),
        ("grep -E ^[A]+$ < $pend", "A\nAAA\n:hit"),
        ("grep -E ^[0]$ < $pend", "0\n:hit"),
        ("grep -E ^[123]$ < $pend", "2\n:hit"),
        ("grep -E [123]+$ < $pend", "123\n2\n:hit"),
        ("grep -E [123]+ < $pend", "123\n2\n:hit"),
        ("grep -E ^[123] < $pend", "123\n2\n:hit"),
        ("grep -E [0-9]+ < $pend", "123\n0\n2\n:hit"),
        ("grep -n [0-9] < $pend", "2:123\n5:0\n6:2\n:hit"),
        ("grep -n ^[0-9] < $pend", "2:123\n5:0\n6:2\n:hit"),
        ("grep -n [[:digit:]] < $pend", "2:123\n5:0\n6:2\n:hit"),
        ("grep -n -E ^[A]+ < $pend", "3:A\n4:AAA\n:hit"),
        ("grep -E -n [0-9] < $pend", "2:123\n5:0\n6:2\n:hit"),
        ("grep -E -n ^[A]+ < $pend", "3:A\n4:AAA\n:hit"),
        ("grep -E ^[A]+ < $pend", "A\nAAA\n:hit"),
        ("grep -E ^[A]+ < $pend 2>$err", "A\nAAA\n:hit"),
        ("grep -E ^[A]+ 2>$err < $pend", "A\nAAA\n:hit"),
        ("grep -n -E ^[A]+ < $pend 2>$err", "3:A\n4:AAA\n:hit"),
        ("grep -E -n ^[A]+ < $pend 2>$err", "3:A\n4:AAA\n:hit"),
        ("grep -E [0-9]+ < $pend 2>$err", "123\n0\n2\n:hit"),
        ("grep -E ^[A-Z]+:foo+ < $quant 2>$err", "ABC:fooo\n:hit"),
        ("grep -E ^[A-Z]+:foo+ 2>$err < $quant", "ABC:fooo\n:hit"),
        (
            "grep -n -E ^[A-Z]+:foo+ < $quant 2>$err",
            "12:ABC:fooo\n:hit",
        ),
        (
            "grep -E ^[0-9]+ms+ < $units 2>$err",
            "123ms\n10ms-2s\n5ms:40us\n:hit",
        ),
        ("grep -E ^([A-Z]+:foo+) < $quant 2>$err", "ABC:fooo\n:hit"),
        ("grep -E ^foo+ < $quant 2>$err", "foo:99:bar\n:hit"),
        ("grep -E ^foo.+ < $quant 2>$err", "foo:99:bar\n:hit"),
        ("grep -E ^[a-z]+123$ < $quant 2>$err", "abc123\n:hit"),
        ("grep -E ^[a-z]+123$ 2>$err < $quant", "abc123\n:hit"),
        ("grep -n -E ^[a-z]+123$ < $quant 2>$err", "8:abc123\n:hit"),
        (
            "grep -1 -E ^[a-z]+123$ < $quant 2>$err",
            "num=7\nabc123\n12/31\n:hit",
        ),
        ("grep -E [a-z]+123$ < $quant 2>$err", "abc123\n:hit"),
        ("grep -E ^[A-Z]+123abc$ < $quant 2>$err", "ABC123abc\n:hit"),
        ("grep -E ^[A-Z]+123abc$ 2>$err < $quant", "ABC123abc\n:hit"),
        ("grep -E [A-Z]+123abc$ < $quant 2>$err", "ABC123abc\n:hit"),
        (
            "grep -E ^[A-Z]+123-abc$ < $quant 2>$err",
            "ABC123-abc\n:hit",
        ),
        ("grep -E ^[A-Z]+:123abc < $quant 2>$err", "ABC:123abc\n:hit"),
        (
            "grep -E ^[A-Z]+123abc+[0-9]+$ < $quant 2>$err",
            "ABC123abccc45\n:hit",
        ),
        (
            "grep -E ^[A-Z]+123abc+[0-9]+$ 2>$err < $quant",
            "ABC123abccc45\n:hit",
        ),
        (
            "grep -E [A-Z]+123abc+[0-9]+$ < $quant 2>$err",
            "ABC123abccc45\n:hit",
        ),
        (
            "grep -E ^[A-Z]+123+[0-9]+$ < $quant 2>$err",
            "ABC12345\n:hit",
        ),
        (
            "grep -E ^[A-Z]+123abc+def$ < $quant 2>$err",
            "ABC123abccdef\n:hit",
        ),
        (
            "grep -E ^foo+bar[0-9]+$ < $alphaq 2>$err",
            "fooobar42\n:hit",
        ),
        (
            "grep -E ^foo+bar[0-9]+$ 2>$err < $alphaq",
            "fooobar42\n:hit",
        ),
        ("grep -E ^foo+bar[0-9]+ < $alphaq 2>$err", "fooobar42\n:hit"),
        ("grep -E ^foo+bar$ < $alphaq 2>$err", "fooobar\n:hit"),
        ("grep -E ^a+b+c$ < $alphaq 2>$err", "aabbc\n:hit"),
        (
            "grep -E ^2026-[0-9][0-9]-[0-9][0-9]$ < $alphaq 2>$err",
            "2026-12-31\n:hit",
        ),
        (
            "grep -E ^2026-[0-9][0-9]-[0-9][0-9]$ 2>$err < $alphaq",
            "2026-12-31\n:hit",
        ),
        (
            "grep -E ^2026-[0-9]{2}-[0-9]{2} < $alphaq 2>$err",
            "2026-12-31\n:hit",
        ),
        (
            "grep -E ^2026-12-[0-9][0-9]$ < $alphaq 2>$err",
            "2026-12-31\n:hit",
        ),
        (
            "grep -E ^2026/[0-9][0-9]/[0-9][0-9]$ < $alphaq 2>$err",
            "2026/12/31\n:hit",
        ),
        (
            "grep -E ^404-[a-z]+$ < $alphaq 2>$err",
            "404-notfound\n:hit",
        ),
        ("grep -E ^2026-12-31$ < $alphaq 2>$err", "2026-12-31\n:hit"),
        ("grep -E ^2026-12-31$ 2>$err < $alphaq", "2026-12-31\n:hit"),
        (
            "grep -E ^2026-[0-9]{2}-31$ < $alphaq 2>$err",
            "2026-12-31\n:hit",
        ),
        (
            "grep -E ^2026-[0-9][0-9]-31$ < $alphaq 2>$err",
            "2026-12-31\n:hit",
        ),
        (
            "grep -E ^2026/[0-9]{2}/31$ < $alphaq 2>$err",
            "2026/12/31\n:hit",
        ),
        ("grep -E ^2026/12/31$ < $alphaq 2>$err", "2026/12/31\n:hit"),
        (
            "grep -E ^[0-9]{4}-12-31$ < $alphaq 2>$err",
            "2026-12-31\n:hit",
        ),
        ("grep -E ^ERROR-404$ < $alphaq 2>$err", "ERROR-404\n:hit"),
        ("grep -E ^ERROR-404$ 2>$err < $alphaq", "ERROR-404\n:hit"),
        (
            "grep -E ^release-2026-12-31$ < $alphaq 2>$err",
            "release-2026-12-31\n:hit",
        ),
        ("grep -E ^v1-2-3$ < $alphaq 2>$err", "v1-2-3\n:hit"),
        (
            "grep -E ^user/123/profile$ < $alphaq 2>$err",
            "user/123/profile\n:hit",
        ),
        (
            "grep -E ^http-404/v2$ < $alphaq 2>$err",
            "http-404/v2\n:hit",
        ),
        ("grep -E ^/api/[0-9]+/$ < $alphaq 2>$err", "/api/42/\n:hit"),
        ("grep -E ^/api/[0-9]+/$ 2>$err < $alphaq", "/api/42/\n:hit"),
        (
            "grep -E ^/api/v1/items/42/$ < $alphaq 2>$err",
            "/api/v1/items/42/\n:hit",
        ),
        ("grep -E ^/api/[0-9]+/ < $alphaq 2>$err", "/api/42/\n:hit"),
        (
            "grep -E ^/api/v1/items/42/ < $alphaq 2>$err",
            "/api/v1/items/42/\n:hit",
        ),
        ("grep -E ^/$ < $alphaq 2>$err", "/\n:hit"),
        ("grep -E ^--flag$ < $alphaq 2>$err", "--flag\n:hit"),
        ("grep -E ^-[a-z]+$ < $alphaq 2>$err", "-opt\n:hit"),
        ("grep -E ^foo(bar)+$ < $alphaq 2>$err", "foobarbar\n:hit"),
        ("grep -E ^foo(bar)+$ 2>$err < $alphaq", "foobarbar\n:hit"),
        ("grep -E ^foo(bar){2}$ < $alphaq 2>$err", "foobarbar\n:hit"),
        (
            "grep -E ^foo(bar)+baz$ < $alphaq 2>$err",
            "foobarbarbaz\n:hit",
        ),
        (
            "grep -E ^foo(bar)+[0-9]+$ < $alphaq 2>$err",
            "foobarbar42\n:hit",
        ),
        (
            "grep -E ^foo(bar-baz)+$ < $alphaq 2>$err",
            "foobar-baz\n:hit",
        ),
        (
            "grep -E ^foo(bar+)+$ < $alphaq 2>$err",
            "foobarbar\nfoobarrbarrr\n:hit",
        ),
        ("grep -E ^item--[0-9]+$ < $alphaq 2>$err", "item--42\n:hit"),
        ("grep -E ^item--[0-9]+$ 2>$err < $alphaq", "item--42\n:hit"),
        (
            "grep -E ^item--[0-9]+ < $alphaq 2>$err",
            "item--42\nitem--2026-12-31\n:hit",
        ),
        (
            "grep -E ^[A-Z]+--[0-9]+$ < $alphaq 2>$err",
            "FOO--123\n:hit",
        ),
        (
            "grep -E ^item--2026-12-31$ < $alphaq 2>$err",
            "item--2026-12-31\n:hit",
        ),
        (
            "grep -E ^user@example[.]org$ < $alphaq 2>$err",
            "user@example.org\n:hit",
        ),
        (
            "grep -E ^user@example[.]org$ 2>$err < $alphaq",
            "user@example.org\n:hit",
        ),
        (
            "grep -E ^user@example[.]org < $alphaq 2>$err",
            "user@example.org\n:hit",
        ),
        (
            "grep -E ^[a-z]+@[a-z]+[.]org$ < $alphaq 2>$err",
            "user@example.org\nbob@domain.org\nuserrrtag@example.org\n:hit",
        ),
        (
            "grep -E ^[a-z0-9._%+-]+@[a-z0-9.-]+[.][a-z]{2,}$ < $alphaq 2>$err",
            "user@example.org\nbob@domain.org\na.b_c+1@sub.ex.io\nuserrrtag@example.org\n:hit",
        ),
        (
            "grep -E ^[^@]+@[^@]+$ < $alphaq 2>$err",
            "user@example.org\nbob@domain.org\na.b_c+1@sub.ex.io\nuserrrtag@example.org\nuser@host:8080\n:hit",
        ),
        (
            "grep -E ^user+tag@example[.]org$ < $alphaq 2>$err",
            "userrrtag@example.org\n:hit",
        ),
        (
            "grep -E ^https://[a-z]+[.]org$ < $alphaq 2>$err",
            "https://example.org\n:hit",
        ),
        ("grep -E ^foo///bar$ < $alphaq 2>$err", "foo///bar\n:hit"),
        (
            "grep -E ^item[-_][0-9]+$ < $alphaq 2>$err",
            "item-42\nitem_42\n:hit",
        ),
        (
            "grep -E ^item[-_][0-9]+$ 2>$err < $alphaq",
            "item-42\nitem_42\n:hit",
        ),
        (
            "grep -E ^item[-_][0-9]+ < $alphaq 2>$err",
            "item-42\nitem_42\n:hit",
        ),
        (
            "grep -E ^item[-_.][0-9]+$ < $alphaq 2>$err",
            "item-42\nitem_42\nitem.42\n:hit",
        ),
        (
            "grep -E ^item[+_][0-9]+$ < $alphaq 2>$err",
            "item_42\nitem+42\n:hit",
        ),
        (
            "grep -E ^item[-+_][0-9]+$ < $alphaq 2>$err",
            "item-42\nitem_42\nitem+42\n:hit",
        ),
        ("grep -E ^item[_][0-9]+$ < $alphaq 2>$err", "item_42\n:hit"),
        ("grep -E ^item[_][0-9]+$ 2>$err < $alphaq", "item_42\n:hit"),
        ("grep -E ^item[_][0-9]+ < $alphaq 2>$err", "item_42\n:hit"),
        ("grep -E [a-z]+[_][0-9]+ < $alphaq 2>$err", "item_42\n:hit"),
        (
            "grep -E [_] < $alphaq 2>$err",
            "a.b_c+1@sub.ex.io\nitem_42\n:hit",
        ),
        (
            "grep -E ^user[@]example[.]org$ < $alphaq 2>$err",
            "user@example.org\n:hit",
        ),
        (
            "grep -E ^user[@]example[.]org$ 2>$err < $alphaq",
            "user@example.org\n:hit",
        ),
        (
            "grep -E ^user[@]example[.]org < $alphaq 2>$err",
            "user@example.org\n:hit",
        ),
        (
            "grep -E ^[a-z]+[@][a-z]+[.]org$ < $alphaq 2>$err",
            "user@example.org\nbob@domain.org\nuserrrtag@example.org\n:hit",
        ),
        (
            "grep -E [@] < $alphaq 2>$err",
            "user@example.org\nbob@domain.org\na.b_c+1@sub.ex.io\nuserrrtag@example.org\nuser@host:8080\n:hit",
        ),
        (
            "grep -E ^item[(][0-9]+[)]$ < $alphaq 2>$err",
            "item(42)\n:hit",
        ),
        (
            "grep -E ^item[(][0-9]+[)]$ 2>$err < $alphaq",
            "item(42)\n:hit",
        ),
        (
            "grep -E ^item[(][0-9]+[)] < $alphaq 2>$err",
            "item(42)\n:hit",
        ),
        ("grep -E ^item[(][0-9]+$ < $alphaq 2>$err", "item(99\n:hit"),
        ("grep -E ^item[)][0-9]+$ < $alphaq 2>$err", "item)99\n:hit"),
        ("grep -E [(][0-9]+[)] < $alphaq 2>$err", "item(42)\n:hit"),
        ("grep -E [(] < $alphaq 2>$err", "item(42)\nitem(99\n:hit"),
        ("grep -E [)] < $alphaq 2>$err", "item(42)\nitem)99\n:hit"),
        (
            "grep -E ^(item[(][0-9]+[)])$ < $alphaq 2>$err",
            "item(42)\n:hit",
        ),
        (
            "grep -E ^item[()][0-9]+$ < $alphaq 2>$err",
            "item(99\nitem)99\n:hit",
        ),
        ("grep -E ^key[:][a-z]+$ < $alphaq 2>$err", "key:val\n:hit"),
        ("grep -E ^key[:][a-z]+$ 2>$err < $alphaq", "key:val\n:hit"),
        ("grep -E ^key[:][a-z]+ < $alphaq 2>$err", "key:val\n:hit"),
        ("grep -E ^key[:]val$ < $alphaq 2>$err", "key:val\n:hit"),
        (
            "grep -E ^host[:][0-9]+$ < $alphaq 2>$err",
            "host:8080\n:hit",
        ),
        (
            "grep -E [-_] < $hyphen 2>$err",
            "item-42\nfoo-bar-9\nitem-foo7\n1-23\n99-abc\n:hit",
        ),
        ("grep -E ^foo.+bar < $quant 2>$err", "foo:99:bar\n:hit"),
        ("grep -E ^[a-z]+:8080 < $quant 2>$err", "port:8080\n:hit"),
        ("grep -E ^[a-z]+:8080$ < $quant 2>$err", "port:8080\n:hit"),
        (
            "grep -1 -E ^[A-Z]+:foo+ < $quant 2>$err",
            "omega\nABC:fooo\nABC123abc\n:hit",
        ),
        ("grep -1 -E ^[A]+ < $pend", "123\nA\nAAA\n0\n:hit"),
        ("grep -E ^[A]{2} < $pend", "AAA\n:hit"),
        ("cat - 2>errors < sample.txt", "alpha\nneedle\nomega\n:hit"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let body = "alpha\nneedle\nomega\n";
        let digits = "alpha\nitem42\na+b\nnum01\nomega\n";
        let anchored = "alpha\n123\n+sign\n\nomega\n";
        let hyphen = "alpha\nitem-42\nfoo-bar-9\nitem-foo7\n1-23\n99-abc\nomega\n";
        let quant = "alpha\n12:34\n01:02:03\nport:8080\n3.14\nkey_42\nnum=7\nabc123\n12/31\nfoo:99:bar\nomega\nABC:fooo\nABC123abc\nABC123-abc\nABC:123abc\nABC123abccc45\nABC12345\nABC123abccdef\n";
        let alphaq = "alpha\nfooobar42\nfooobar\naabbc\n2026-12-31\n2026/12/31\n404-notfound\nERROR-404\nrelease-2026-12-31\nv1-2-3\nuser/123/profile\nhttp-404/v2\n/api/42/\n/api/v1/items/42/\n/\n--flag\n-opt\nfoobarbar\nfoobarbarbaz\nfoobarbar42\nfoobar-baz\nfoobarrbarrr\nitem--42\nFOO--123\nitem--2026-12-31\nuser@example.org\nbob@domain.org\na.b_c+1@sub.ex.io\nuserrrtag@example.org\nuser@host:8080\nhttps://example.org\nfoo///bar\nitem-42\nitem_42\nitem.42\nitem+42\nitem(42)\nitem(99\nitem)99\nkey:val\nhost:8080\n";
        let units = "alpha\n123ms\nitem45ms\nrunning\n10ms-2s\n5ms:40us\nv2rc1\n99%\nomega\n";
        let punct = "alpha\n3.14\n1.2.3\n10-20\n2026-12-31\n1+2\n12:34\n12/31\n4.5ms\nomega\n";
        let groups = "alpha\n1.2.3\n192.168.0.1\nfoo-bar-9\na/b/c\nhost1.example.com\n1.2.ms\nitem42\nomega\n";
        let comma = "alpha\n3.14\n2,5\n1.2,3\nkey:val\n+42\n-7\na_1.b-2\nomega\n";
        let nested = "alpha\n3,14\n+1.5\nYWJj+/=\nhost:8080\nitem-42\n12ms\n1+2\nfoo-bar-baz\n/usr/local/bin\nfoo/99\nhttps://example\nabab\nfoo-foo-7\nomega\n";
        let colons =
            "alpha\n12:34:56\nfe80::1\n2026-12-31.12:34\nhttps://ex.io/a_1\nkey:val\nomega\n";
        let neg = "alpha\n0101\n1221\nabba\n12:34\nnnn\nomega\n";
        let pend = "alpha\n123\nA\nAAA\n0\n2\nomega\n";
        let paths = "head\n/usr/local/bin\n/tmp/2026/file\n/usr/local/n\n/tmp/foo-1\n/my-dir/2026/file\n/tmp\n";
        fs::write(dir.join("sample.txt"), body).unwrap();
        fs::write(dir.join("digits.txt"), digits).unwrap();
        fs::write(dir.join("anchored.txt"), anchored).unwrap();
        fs::write(dir.join("hyphen.txt"), hyphen).unwrap();
        fs::write(dir.join("quant.txt"), quant).unwrap();
        fs::write(dir.join("alphaq.txt"), alphaq).unwrap();
        fs::write(dir.join("units.txt"), units).unwrap();
        fs::write(dir.join("punct.txt"), punct).unwrap();
        fs::write(dir.join("groups.txt"), groups).unwrap();
        fs::write(dir.join("comma.txt"), comma).unwrap();
        fs::write(dir.join("nested.txt"), nested).unwrap();
        fs::write(dir.join("colons.txt"), colons).unwrap();
        fs::write(dir.join("neg.txt"), neg).unwrap();
        fs::write(dir.join("pend.txt"), pend).unwrap();
        fs::write(dir.join("paths.txt"), paths).unwrap();
        fs::write(dir.join("0"), body).unwrap();
        fs::write(dir.join("file"), body).unwrap();
        let condition = piped_fixture(dir, condition);
        let source = format!(
            "let input = 'sample.txt'\nlet digits = 'digits.txt'\nlet anchored = 'anchored.txt'\nlet hyphen = 'hyphen.txt'\nlet quant = 'quant.txt'\nlet alphaq = 'alphaq.txt'\nlet units = 'units.txt'\nlet punct = 'punct.txt'\nlet groups = 'groups.txt'\nlet comma = 'comma.txt'\nlet nested = 'nested.txt'\nlet colons = 'colons.txt'\nlet neg = 'neg.txt'\nlet pend = 'pend.txt'\nlet paths = 'paths.txt'\nlet err = 'err.log'\nlet tmp = 1\nlet n = 3\nif {condition} {{\nprintf ':hit'\n}}\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{source}: {checked:?}");
        let out = run(dir, false);
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(out.stdout, expected.as_bytes(), "{source}");
        assert_eq!(fs::read_to_string(dir.join("sample.txt")).unwrap(), body);
        assert_eq!(fs::read_to_string(dir.join("digits.txt")).unwrap(), digits);
        assert_eq!(
            fs::read_to_string(dir.join("anchored.txt")).unwrap(),
            anchored
        );
        assert_eq!(fs::read_to_string(dir.join("hyphen.txt")).unwrap(), hyphen);
        assert_eq!(fs::read_to_string(dir.join("quant.txt")).unwrap(), quant);
        assert_eq!(fs::read_to_string(dir.join("alphaq.txt")).unwrap(), alphaq);
        assert_eq!(fs::read_to_string(dir.join("units.txt")).unwrap(), units);
        assert_eq!(fs::read_to_string(dir.join("punct.txt")).unwrap(), punct);
        assert_eq!(fs::read_to_string(dir.join("groups.txt")).unwrap(), groups);
        assert_eq!(fs::read_to_string(dir.join("comma.txt")).unwrap(), comma);
        assert_eq!(fs::read_to_string(dir.join("nested.txt")).unwrap(), nested);
        assert_eq!(fs::read_to_string(dir.join("colons.txt")).unwrap(), colons);
        assert_eq!(fs::read_to_string(dir.join("neg.txt")).unwrap(), neg);
        assert_eq!(fs::read_to_string(dir.join("pend.txt")).unwrap(), pend);
        assert_eq!(fs::read_to_string(dir.join("paths.txt")).unwrap(), paths);
        assert_eq!(fs::read_to_string(dir.join("0")).unwrap(), body);
    }
    // Verify a quantified regex search in a condition header preserves actual
    // stderr redirection bytes while leaving the input file untouched.
    for (pattern, body, expected) in [
        ("^[A]+", "alpha\n123\nA\nAAA\nomega\n", "A\nAAA\n:hit"),
        ("^[A-Z]+:foo+", "alpha\nABC:fooo\nomega\n", "ABC:fooo\n:hit"),
        ("^[A-Z]+123$", "alpha\nABC123\nomega\n", "ABC123\n:hit"),
        (
            "^[A-Z]+123abc$",
            "alpha\nABC123abc\nomega\n",
            "ABC123abc\n:hit",
        ),
        (
            "^[A-Z]+123abc+[0-9]+$",
            "alpha\nABC123abccc45\nomega\n",
            "ABC123abccc45\n:hit",
        ),
        (
            "^foo+bar[0-9]+$",
            "alpha\nfooobar42\nomega\n",
            "fooobar42\n:hit",
        ),
        (
            "^2026-[0-9][0-9]-[0-9][0-9]$",
            "alpha\n2026-12-31\nomega\n",
            "2026-12-31\n:hit",
        ),
        (
            "^2026-12-31$",
            "alpha\n2026-12-31\nomega\n",
            "2026-12-31\n:hit",
        ),
        (
            "^2026-[0-9]{2}-31$",
            "alpha\n2026-12-31\nomega\n",
            "2026-12-31\n:hit",
        ),
        (
            "^ERROR-404$",
            "alpha\nERROR-404\nomega\n",
            "ERROR-404\n:hit",
        ),
        (
            "^release-2026-12-31$",
            "alpha\nrelease-2026-12-31\nomega\n",
            "release-2026-12-31\n:hit",
        ),
        (
            "^/api/[0-9]+/$",
            "alpha\n/api/42/\nomega\n",
            "/api/42/\n:hit",
        ),
        (
            "^/api/v1/items/42/$",
            "alpha\n/api/v1/items/42/\nomega\n",
            "/api/v1/items/42/\n:hit",
        ),
        (
            "^foo(bar)+$",
            "alpha\nfoobarbar\nomega\n",
            "foobarbar\n:hit",
        ),
        (
            "^item--[0-9]+$",
            "alpha\nitem--42\nomega\n",
            "item--42\n:hit",
        ),
        (
            "^user@example[.]org$",
            "alpha\nuser@example.org\nomega\n",
            "user@example.org\n:hit",
        ),
        (
            "^item[-_][0-9]+$",
            "alpha\nitem-42\nitem_42\nomega\n",
            "item-42\nitem_42\n:hit",
        ),
        (
            "^item[_][0-9]+$",
            "alpha\nitem-42\nitem_42\nomega\n",
            "item_42\n:hit",
        ),
        (
            "^user[@]example[.]org$",
            "alpha\nuser@example.org\nomega\n",
            "user@example.org\n:hit",
        ),
        (
            "^item[(][0-9]+[)]$",
            "alpha\nitem(42)\nomega\n",
            "item(42)\n:hit",
        ),
        ("^key[:][a-z]+$", "alpha\nkey:val\nomega\n", "key:val\n:hit"),
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("pend.txt"), body).unwrap();
        let emit = dir.join("emit");
        fs::write(&emit, "#!/bin/sh\nprintf 'warn\\n' >&2\ngrep \"$@\"\n").unwrap();
        fs::set_permissions(&emit, fs::Permissions::from_mode(0o700)).unwrap();
        let source = format!(
            "let input = 'pend.txt'\nlet err = 'err.log'\nif cat $input | emit -E {pattern} 2>>$err {{\nprintf ':hit'\n}}\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        let checked = run(dir, true);
        assert!(checked.status.success(), "{source}: {checked:?}");
        let out = run(dir, false);
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(out.stdout, expected.as_bytes());
        assert_eq!(fs::read_to_string(dir.join("err.log")).unwrap(), "warn\n");
        assert_eq!(fs::read_to_string(dir.join("pend.txt")).unwrap(), body);
    }
}

#[test]
fn bound_underscore_char_class_still_rejected() {
    for condition in [
        "true && probe -E ^item[_][0-9]+$<0 2>existing",
        "true && probe [_]<0 2>existing",
        "true && probe -E ^user[@_]example[.]org$<0 2>existing",
    ] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let probe = dir.join("probe");
        fs::write(&probe, "#!/bin/sh\nprintf called > invoked\n").unwrap();
        fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
        let source = format!(
            "let _ = 3\nprintf before > earlier\nif {condition} {{\n}}\nprintf after > later\n"
        );
        fs::write(dir.join("test.rush"), &source).unwrap();
        for (name, bytes) in [("0", b"zero\0\xfe\n"), ("existing", b"keep\0\xff\n")] {
            fs::write(dir.join(name), bytes).unwrap();
        }
        for check in [true, false] {
            let out = run(dir, check);
            let label = format!("{source} check={check}: {out:?}");
            assert_eq!(out.status.code(), Some(2), "{label}");
            for marker in ["earlier", "invoked", "later"] {
                assert!(!dir.join(marker).exists(), "{marker} created for {label}");
            }
            assert_eq!(fs::read(dir.join("0")).unwrap(), b"zero\0\xfe\n", "{label}");
            assert_eq!(
                fs::read(dir.join("existing")).unwrap(),
                b"keep\0\xff\n",
                "{label}"
            );
        }
    }
}

fn assert_bracket_pattern(condition: &str, expected: &str, stderr: &str) {
    let sample = b"alpha\n[ERROR] boom\n[ERROR]\n[WARN]\n[tag:12]\nitem[42]\n]99\nplain\nomega\n";
    assert_bracket_pattern_with_sample(condition, sample, expected, stderr);
}

fn assert_bracket_pattern_with_sample(
    condition: &str,
    sample: &[u8],
    expected: &str,
    stderr: &str,
) {
    assert_pattern_with_bindings(
        condition,
        sample,
        expected,
        stderr,
        "let input = 'sample.txt'",
        "",
    );
}

fn assert_pattern_with_bindings(
    condition: &str,
    sample: &[u8],
    expected: &str,
    stderr: &str,
    bindings: &str,
    after: &str,
) {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let input = dir.join("sample.txt");
    let err = dir.join("err.log");
    fs::write(&input, sample).unwrap();
    let emit = dir.join("emit");
    fs::write(&emit, "#!/bin/sh\nprintf 'warn\\n' >&2\ngrep \"$@\"\n").unwrap();
    fs::set_permissions(&emit, fs::Permissions::from_mode(0o700)).unwrap();
    let condition = piped_fixture(dir, condition);
    let source =
        format!("{bindings}\nlet err = 'err.log'\nif {condition} {{\nprintf ':hit'\n}}\n{after}");
    fs::write(dir.join("test.rush"), &source).unwrap();
    let checked = run_bracket_redirect(dir, true, "sample.txt");
    assert!(checked.status.success(), "{source}: {checked:?}");
    assert_eq!(
        checked.stdout,
        "構文 OK（未実行・値と外部コマンドは未判定）\n".as_bytes(),
        "{source}: {checked:?}"
    );
    assert!(checked.stderr.is_empty(), "{source}: {checked:?}");
    assert!(!err.exists(), "{source}");
    assert_eq!(fs::read(&input).unwrap(), sample, "{source}");

    let out = run_bracket_redirect(dir, false, "sample.txt");
    assert!(out.status.success(), "{source}: {out:?}");
    assert_eq!(out.stdout, expected.as_bytes(), "{source}");
    assert!(out.stderr.is_empty(), "{source}: {out:?}");
    assert_eq!(fs::read(err).unwrap(), stderr.as_bytes(), "{source}");
    assert_eq!(fs::read(input).unwrap(), sample, "{source}");
}

#[test]
fn literal_bracket_patterns_preserve_both_redirect_orders() {
    for (pattern, expected) in [
        ("^[[]ERROR[]]", "[ERROR] boom\n[ERROR]\n:hit"),
        ("^[[][^]]+[]]$", "[ERROR]\n[WARN]\n[tag:12]\n:hit"),
    ] {
        for (command, stderr) in [("grep", ""), ("emit", "warn\n")] {
            for redirects in ["< $input 2>$err", "2>$err < $input"] {
                let condition = format!("{command} -E {pattern} {redirects}");
                assert_bracket_pattern(&condition, expected, stderr);
            }
        }
    }
}

#[test]
fn grep_upper_class_and_literal_colon_preserve_both_redirect_orders() {
    let sample = b"ERROR: message\nERROR\nINFO: other\n";
    let expected = "ERROR: message\nINFO: other\n:hit";
    for (command, stderr) in [("grep", ""), ("emit", "warn\n")] {
        for redirects in ["< $input 2>$err", "2>$err < $input"] {
            let condition = format!("{command} -E ^[[:upper:]]+[:] {redirects}");
            assert_bracket_pattern_with_sample(&condition, sample, expected, stderr);
        }
    }
}

#[test]
fn grep_bracket_patterns_mix_literals_classes_and_groups() {
    for (pattern, expected) in [
        ("^[[][[:upper:]]+[]]$", "[ERROR]\n[WARN]\n:hit"),
        ("^item[[]42[]]$", "item[42]\n:hit"),
        ("^item[[][0-9]+[]]$", "item[42]\n:hit"),
        ("^([[]ERROR[]])$", "[ERROR]\n:hit"),
        ("^[[][a-z]+[:][0-9]+[]]$", "[tag:12]\n:hit"),
        ("^[]][0-9]+$", "]99\n:hit"),
        ("^[^][]+$", "alpha\nplain\nomega\n:hit"),
        ("[abc]", "alpha\n[ERROR] boom\n[tag:12]\nplain\nomega\n:hit"),
    ] {
        assert_bracket_pattern(&format!("grep -E {pattern} < $input 2>$err"), expected, "");
    }
}

#[test]
fn grep_literal_bracket_patterns_preserve_option_order() {
    for (args, expected) in [
        ("-n -E ^[[]ERROR[]]", "2:[ERROR] boom\n3:[ERROR]\n:hit"),
        (
            "-E -n ^[[][^]]+[]]$",
            "3:[ERROR]\n4:[WARN]\n5:[tag:12]\n:hit",
        ),
        (
            "-1 -E ^[[]ERROR[]]",
            "alpha\n[ERROR] boom\n[ERROR]\n[WARN]\n:hit",
        ),
    ] {
        assert_bracket_pattern(&format!("grep {args} < $input 2>$err"), expected, "");
    }
}

#[test]
fn malformed_or_expression_like_bracket_patterns_never_run_or_redirect() {
    for condition in [
        "probe -E ^[[]ERROR[]<0 2>existing",
        "probe -E ^[[]ERROR[]]]$<0 2>existing",
        "probe -E ^[[][^]]+[]<0 2>existing",
        "probe -E [^]<0 2>existing",
        "probe -E [[:bogus:]]<0 2>existing",
        "probe -max [foo[0]<0 2>existing",
        "probe -max [argv[0]]<0 2>existing",
        "probe -E ^item[0]$<0 2>existing",
        "probe -E ^[[][0]$<0 2>existing",
        "probe -E ^[[][n]$<0 2>existing",
        "probe -max [missing]<0 2>existing",
        "probe -max [missing] 2>existing < 0",
        "probe -E ^[[]ERROR[]] == 1",
        "probe -E ^[[]ERROR[]] + 2>0",
        "probe -E ^[[][^]]+[]]$ + 2>0",
        "probe +1 ^[[]ERROR[]]<0 2>existing",
        "probe +1 ^[[][^]]+[]]$<0 2>existing",
    ] {
        assert_bracket_condition_rejected(&format!("true && {condition}"), "0");
    }
}

#[test]
fn bracket_patterns_with_expression_like_input_targets_never_run_or_redirect() {
    for target in ["(0)", "((0))", "(n)", "n[0]", "f(n)", "$n+1", "@pin"] {
        let condition = format!("true && probe -max [missing]<{target} 2>existing");
        assert_bracket_condition_rejected(&condition, target);
    }
    for prefix in ["", "true && "] {
        let condition = format!("{prefix}probe -E ^[[:upper:]]+[:]<(0) 2>existing");
        assert_bracket_condition_rejected(&condition, "(0)");
    }
}

#[test]
fn consecutive_indices_never_run_or_redirect_in_any_stage() {
    for prefix in ["", "true && ", "false || ", "true | "] {
        for args in [
            "[missing][other]<0 2>existing",
            "[missing][other][third]<0 2>existing",
            "[unknown][n]<0 2>existing",
            "[n][unknown]<0 2>existing",
            "[n][n]<0 2>existing",
            "[missing][other] 2>existing < 0",
            "[missing][:]<0 2>existing",
            "^([missing][other])$<0 2>existing",
        ] {
            let condition = format!("{prefix}probe -max {args}");
            assert_bracket_condition_rejected(&condition, "0");
        }
        let grouped = format!("{prefix}probe -max [missing][other]<(0) 2>existing");
        assert_bracket_condition_rejected(&grouped, "(0)");
    }
}

#[test]
fn ambiguous_numeric_indices_never_run_or_redirect_in_any_stage() {
    for prefix in ["", "true && ", "false || ", "true | "] {
        for args in [
            "-max [01]<0 2>existing",
            "-max [01][02]<0 2>existing",
            "-max [0][1]<0 2>existing",
            "-max [12][34][56]<0 2>existing",
            "-max [123]<0 2>existing",
            "-E ^[[:upper:]]+[0]$<0 2>existing",
            "-max [01]+ 2>0",
            "-E [01]+ 2>0",
        ] {
            let condition = format!("{prefix}probe {args}");
            assert_bracket_condition_rejected(&condition, "0");
        }
    }
}

fn run_bracket_redirect(dir: &Path, check: bool, input: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rush"))
        .args(check.then_some("--check"))
        .arg("test.rush")
        .current_dir(dir)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", ".:/usr/bin:/bin")
        .env("TMPDIR", dir)
        .env("TMP", dir)
        .env("TEMP", dir)
        .env("INPUT", input)
        .output()
        .unwrap()
}

#[test]
fn arithmetic_after_bracket_redirects_never_runs_in_any_stage() {
    for prefix in ["", "true && ", "false || ", "true | "] {
        for args in [
            "[01]<$n + 1 2>existing",
            "[01]+ 2>$n + 1",
            "[01]<$n +1 2>existing",
            "[01]<$n -n 2>existing",
            "[01]<$n mod 2 2>existing",
            "[01]<$n == 0 2>existing",
            "[01]+ 2>$n +1",
            "[01]<$n 2>existing + 1",
            "[01]+ 2>$n < existing + 1",
            "[01]<$env.INPUT + 1 2>existing",
            "[01]<$data.2024 + 1 2>existing",
            "[01]<$data.2024+1 2>existing",
            "[01]+ 2>$data.input + 1",
            "[01]<$data.nested.field 2>existing +1",
            "[01]+ 2>$env.INPUT < existing +1",
        ] {
            let bindings = r#"let n = 0
let data = (printf '%s' '{"input":"0","2024":"0","nested":{"field":"0"}}').json()"#;
            let condition = format!("{prefix}probe -max {args}");
            assert_rejected_with_bindings(&condition, "0", bindings);
        }
        for arithmetic in [" + 1", "+1"] {
            let condition = format!("{prefix}probe -max [01]<@file:rows{arithmetic} 2>existing");
            assert_rejected_with_bindings(&condition, "0", "pin rows cat 0");
        }
    }
}

#[test]
fn digit_only_regex_class_preserves_dotted_inputs_in_both_redirect_orders() {
    let sample = "ABC0\nABC1\nabc0\nABC00\nZ0\n0\nZ0a\n";
    let bindings = r#"let saved = printf 'sample.txt'
let data = (printf '%s' '{"input":"sample.txt","2024":"sample.txt","nested":{"field":"sample.txt"}}').json()"#;
    for target in [
        "$env.INPUT",
        "$data.input",
        "$data.2024",
        "@file:rows",
        "$data.nested.field",
        "$saved.text().trim()",
    ] {
        for (command, stderr) in [("grep", ""), ("emit", "warn\n")] {
            for redirects in [format!("< {target} 2>$err"), format!("2>$err < {target}")] {
                let condition = format!("{command} -E ^[[:upper:]]+[0]$ {redirects}");
                if target == "@file:rows" {
                    let expected =
                        format!("[pin rows] {} bytes\nABC0\nZ0\n:hit{sample}", sample.len());
                    assert_pattern_with_bindings(
                        &condition,
                        sample.as_bytes(),
                        &expected,
                        stderr,
                        "pin rows cat sample.txt",
                        "cat @file:rows\n",
                    );
                    continue;
                }
                for (suffix, expected) in [("", "ABC0\nZ0\n:hit"), (" -n", "1:ABC0\n5:Z0\n:hit")] {
                    assert_pattern_with_bindings(
                        &format!("{condition}{suffix}"),
                        sample.as_bytes(),
                        expected,
                        stderr,
                        bindings,
                        "",
                    );
                }
            }
        }
    }
}

#[test]
fn digit_only_regex_classes_preserve_both_redirect_orders() {
    let sample = b"ABC0\nZ0\nABC1\nabc0\nABC00\n0ABC\n0Z\n1ABC\n0abc\n\
                   00\n02\n10\n12\n01\n22\n102\nABC0xyz\nZ0a\nABC1xyz\nABC0XYZ\n";
    for (pattern, expected) in [
        ("^[[:upper:]]+[0]$", "ABC0\nZ0\n:hit"),
        ("^[0][A-Z]+$", "0ABC\n0Z\n:hit"),
        ("^[01][02]$", "00\n02\n10\n12\n:hit"),
        ("^[A-Z]+[0][a-z]+$", "ABC0xyz\nZ0a\n:hit"),
    ] {
        for (command, stderr) in [("grep", ""), ("emit", "warn\n")] {
            for redirects in ["< $input 2>$err", "2>$err < $input"] {
                let condition = format!("{command} -E {pattern} {redirects}");
                assert_bracket_pattern_with_sample(&condition, sample, expected, stderr);
            }
        }
    }
}

#[test]
fn consecutive_regex_classes_preserve_both_redirect_orders() {
    let sample = b":0\n:abc\n:12\n12\n:\nx:12\n:12x\nad\ncf\nfa\nac\n";
    for (pattern, expected) in [
        ("^[:][0-9]+$", ":0\n:12\n:hit"),
        ("^([:][[:digit:]]+)$", ":0\n:12\n:hit"),
        ("^[:][a-z]+$", ":abc\n:hit"),
        ("[abc][def]", "ad\ncf\n:hit"),
    ] {
        for (command, stderr) in [("grep", ""), ("emit", "warn\n")] {
            for redirects in ["< $input 2>$err", "2>$err < $input"] {
                let condition = format!("{command} -E {pattern} {redirects}");
                assert_bracket_pattern_with_sample(&condition, sample, expected, stderr);
            }
        }
    }
}

fn assert_bracket_condition_rejected(condition: &str, target: &str) {
    assert_rejected_with_bindings(condition, target, "let n = 3");
}

fn assert_rejected_with_bindings(condition: &str, target: &str, bindings: &str) {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let probe = dir.join("probe");
    fs::write(&probe, "#!/bin/sh\nprintf called > invoked\n").unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
    let source = format!(
        "{bindings}\nprintf before > earlier\nif {condition} {{\n}}\nprintf after > later\n"
    );
    fs::write(dir.join("test.rush"), &source).unwrap();
    let files = [(target, b"zero\0\xfe\n"), ("existing", b"keep\0\xff\n")];
    for (name, bytes) in files {
        fs::write(dir.join(name), bytes).unwrap();
    }
    for check in [true, false] {
        let out = run_bracket_redirect(dir, check, target);
        let label = format!("{source} check={check}: {out:?}");
        assert_eq!(out.status.code(), Some(2), "{label}");
        for marker in ["earlier", "invoked", "later"] {
            assert!(!dir.join(marker).exists(), "{marker} created for {label}");
        }
        for (name, bytes) in files {
            assert_eq!(fs::read(dir.join(name)).unwrap(), bytes, "{name}: {label}");
        }
    }
}
