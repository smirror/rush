#[path = "../src/language.rs"]
mod language;
#[path = "../src/word.rs"]
mod word;

use language::{Host, Language, Variables};
use std::{
    fs,
    process::{Command, Output, Stdio},
    time::Duration,
};
use tempfile::tempdir;
use wait_timeout::ChildExt;

fn script(source: &str) -> Output {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("test.rush"), source).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rush"))
        .arg("test.rush")
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if child
        .wait_timeout(Duration::from_secs(5))
        .unwrap()
        .is_none()
    {
        let _ = child.kill();
        child.wait().unwrap();
        panic!("rush did not return after {source:?}");
    }
    child.wait_with_output().unwrap()
}

#[test]
fn captures_the_same_pipeline_and_iterates_lines_without_word_splitting() {
    let out = script(
        r#"
# Same pipeline as a statement and as an expression
printf '%s\n' 'a b' '' | cat
let result = printf '%s\n' 'a b' '' | cat
if result.status == 0 {
    for file in result.lines() {
        printf '<%s>\n' $file
    }
} else {
    exit 9
}
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"a b\n\n<a b>\n<>\n");
    assert!(out.stderr.is_empty(), "{out:?}");
}

#[test]
fn literal_and_json_values_are_data_not_command_syntax() {
    let out = script(
        r#"
let value = 'a | b && false > marker'
let data = (printf '%s' '{"nested":{"field":"a b"},"items":[1,2]}').json()
let text = (printf ' ) \n').text().trim()
printf '<%s>\n' $value '$value' "$value" pre$value $data.nested.field $text
for item in data.items {
    printf '%s' $item
}
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        out.stdout,
        b"<a | b && false > marker>\n<$value>\n<$value>\n<pre$value>\n<a b>\n<)>\n12"
    );
}

#[test]
fn json_null_stays_typed_through_function_calls_until_concatenation() {
    let out = script(
        r#"
let data = (printf '%s' '{"value":null,"text":"null","empty":"","items":["null","",true,2]}').json()
fn show x {
    if x == 'null' {
        exit 7
    }
    if x == data.value {
        let text = ++ '' $x
        printf '<%s>' $text
    }
}
show $data.value
show $data.value | cat
printf '<%s>' $data.text $data.empty ...$data.items
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"<null><null><null><><null><><true><2>");
}

#[test]
fn nonzero_is_a_result_and_does_not_merge_stderr_into_stdout() {
    let out = script(
        r#"
let r = cat missing-file
let err = r.stderr.text()
let text = r.stdout.text()
if false {
    exit 8
} else {
    if r.status != 0 {
        printf '<%s> %s' $text $err
    }
}
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.starts_with("<> ") && stdout.contains("missing-file"),
        "{stdout}"
    );
}

#[test]
fn malformed_json_and_invalid_utf8_stop_the_script_only_at_conversion() {
    for (source, conversion, reason) in [("[", "json", "JSON"), (r"\377", "text", "UTF-8")] {
        let out = script(&format!(
            r#"
let raw = (printf '{source}').bytes()
let n = raw.len()
printf '%s' $n
let invalid = raw.{conversion}()
printf unreachable
"#
        ));
        assert!(!out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"1");
        assert!(String::from_utf8(out.stderr).unwrap().contains(reason));
    }
}

#[test]
fn awaits_a_pipeline_and_cancels_another_job() {
    let out = script(
        r#"
let job = spawn printf 'a b' | cat
let slow = spawn sleep 10
let r = await job
cancel slow
let text = r.text()
printf '%s:%s' $r.status $text
"#,
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"0:a b");
}

#[test]
fn async_results_observe_failure_duration_and_cancellation() {
    let output = script(
        r#"
let delayed = spawn sleep 0.05 | false
let pending = spawn sleep 30
let cancelled = cancel pending
let failed = await delayed
printf '%s %s %s' $failed.status $failed.duration $cancelled.status
false
let ok = 1
exit
"#,
    );
    assert!(output.status.success(), "{output:?}");
    let line = std::str::from_utf8(&output.stdout).unwrap();
    let fields: Vec<i32> = line
        .split_whitespace()
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(fields[0], 1);
    assert!(fields[1] >= 40, "elapsed ms: {}", fields[1]);
    assert_eq!(fields[2], 137);
}

#[test]
fn output_budget_only_applies_to_captured_streams() {
    let out = script("head -c 9000000 /dev/zero | wc -c\nlet r = head -c 9000000 /dev/zero\n");
    assert_eq!(std::str::from_utf8(&out.stdout).unwrap().trim(), "9000000");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("8 MiB"));
}

#[test]
fn return_stops_only_the_current_function_and_propagates_through_try() {
    let program = r#"fn inner {
    for item in (printf 'one\ntwo\n').lines() {
        if item == 'one' {
            printf before
            return 37
        }
        printf wrong
    }
    printf wrong
}
fn outer {
    inner
    printf after
    return
    printf wrong
}
outer
try: inner
printf wrong
"#;
    let out = script(program);
    assert_eq!(out.status.code(), Some(37), "{out:?}");
    assert_eq!(out.stdout, b"beforeafterbefore");
    let out = script("fn f {\nfor x in stream lines yes {\nreturn 38\n}\n}\nf");
    assert_eq!(out.status.code(), Some(38), "{out:?}");
    for bad in [
        "printf wrong\nreturn",
        "fn f {\nreturn 256\n}",
        "fn f {\nreturn 1 2\n}",
        "fn return {\ntrue\n}",
        "true | return",
    ] {
        let out = script(bad);
        assert_eq!(out.status.code(), Some(2), "{bad}: {out:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn exit_inside_a_function_stops_nested_blocks_and_the_script() {
    let out = script(
        r#"
fn stop item {
    printf '%s' $item
    exit 7
}
for item in (printf 'first\nsecond\n').lines() {
    stop $item
    printf unreachable
}
printf unreachable
"#,
    );
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(out.stdout, b"first");
}

#[derive(Default)]
struct Recorder(Vec<String>);

impl Host for Recorder {
    fn set_status(&mut self, status: &language::Outcome) {
        // This host only returns numeric statuses; neither a missing program
        // nor a signal can be inferred from a return value.
        assert!(!status.launch_failed && status.signal.is_none());
    }

    fn run(&mut self, line: &str, lang: &mut Language) -> Result<language::Outcome, String> {
        let vars = &lang.vars;
        if line == "invoke_stage" {
            let call = vars.bind_stage("f", ["'two words|$x'"].into_iter(), self)?;
            let wire = serde_json::to_vec(&call).unwrap();
            return serde_json::from_slice::<language::Call>(&wire)
                .unwrap()
                .invoke(self)
                .map(|(code, _)| language::Outcome::status(code));
        }
        assert!(
            !vars.has_function(line.split_ascii_whitespace().next().unwrap()),
            "direct function dispatched as external: {line}"
        );
        let value = match line.strip_prefix("show $") {
            Some(name) => vars.expand(name)?,
            None => line.to_owned(),
        };
        self.0.push(value);
        Ok(language::Outcome::status(0))
    }

    fn capture(&mut self, line: &str, _: &Variables, background: bool) -> Result<usize, String> {
        self.0.push(format!("capture {background}: {line}"));
        Ok(self.0.len())
    }

    fn wait(&mut self, id: usize, cancel: bool) -> Result<language::Output, String> {
        self.0.push(format!("wait {id}: {cancel}"));
        Ok(language::Output {
            stdout: b" one two \r\n\n".to_vec(),
            stderr: vec![0xff],
            status: 12,
            stages: vec![(12, None)],
            duration: Duration::from_millis(123),
        })
    }

    fn exiting(&self) -> bool {
        false
    }
}

#[test]
fn function_snapshot_preserves_typed_values_and_return() {
    let mut host = Recorder::default();
    let code = Language::default()
        .eval(
            "fn f arg {\nshow $arg\nreturn 29\nshow wrong\n}\ninvoke_stage",
            &mut host,
        )
        .unwrap();
    assert_eq!(code, 29);
    assert_eq!(host.0, ["two words|$x"]);
}

#[test]
fn check_visits_unexecuted_branches_and_definitions() {
    for (source, n) in [
        ("if true {\n} else {\nlet r = (bad).text()\n}", 3),
        ("fn f {\nlet r = spawn bad\n}", 2),
    ] {
        assert_eq!(
            language::check(
                source,
                0,
                |line, capture, _| if capture && line == "bad" {
                    Err("invalid".into())
                } else {
                    Ok(())
                },
                &|_| false
            ),
            Err(format!("{n} 行目: invalid"))
        );
    }
}

#[test]
fn job_actions_only_in_direct_language_positions() {
    for verb in ["await", "cancel"] {
        for prefix in ["", "try: ", "if ", "let r = "] {
            assert!(
                language::editing_job(&format!("{prefix}{verb} job"))
                    .unwrap()
                    .starts_with(verb)
            );
        }
        for line in [
            format!("./{verb} job"),
            format!("let r = ({verb} job)"),
            format!("let r = spawn {verb} job"),
            format!("if {verb} == value {{"),
            format!("{verb}　job"),
        ] {
            assert_eq!(language::editing_job(&line), None, "{line}");
        }
    }
}

#[test]
fn arithmetic_prefix_is_independent_of_operator_spacing() {
    // All 25 pairs of operators and 16 placements of the four word breaks.
    // The real executable tests separately assert command and file effects.
    let ops = ['+', '-', '*', '/', '%'];
    for a in ops {
        for b in ops {
            for mask in 0u8..16 {
                let gap = |bit: u8| if mask & (1 << bit) == 0 { "" } else { " " };
                for lhs in ["1", "n", "$n", "n.value", "$n.value", "-1"] {
                    for rhs in [
                        "2<0 2>existing",
                        "n<0 2>existing",
                        "$n<0 2>existing",
                        "n.value<0 2>existing",
                        "-1<0 2>existing",
                        "2>0",
                        "o>0",
                        "2==3 2>existing",
                        "n!=3 2>existing",
                    ] {
                        let src = format!(
                            "let n = 3\nlet o = 2\nfirst\nif true && probe{}{a}{}{lhs}{}{b}{}{rhs} {{\n}}",
                            gap(0),
                            gap(1),
                            gap(2),
                            gap(3)
                        );
                        assert!(
                            language::check(&src, 0, |_, _, _| Ok(()), &|_| false).is_err(),
                            "{src}"
                        );
                        let mut host = Recorder::default();
                        assert!(Language::default().eval(&src, &mut host).is_err(), "{src}");
                        assert!(host.0.is_empty(), "{src}: {:?}", host.0);
                    }
                }
            }
        }
    }
}

#[test]
fn comparison_rhs_spacing_cannot_turn_a_value_into_a_redirect_path() {
    // The command grammar sees only the first word as a path. Include
    // every cut in the right-hand chain, in particular `0+ 1` and `n+ 1`.
    for left in ["probe + 2>", "probe + o>", "probe +1+2<"] {
        for first in ["0", "n", "$n", "n.value", "-1"] {
            for a in ['+', '-', '*', '/', '%'] {
                for b in ['+', '-', '*', '/', '%'] {
                    for mask in 0u8..16 {
                        let gap = |bit: u8| if mask & (1 << bit) == 0 { "" } else { " " };
                        let src = format!(
                            "let n = 3\nlet o = 2\nfirst\nif true && {left}{first}{}{a}{}1{}{b}{}n 2>existing {{\n}}",
                            gap(0),
                            gap(1),
                            gap(2),
                            gap(3)
                        );
                        assert!(
                            language::check(&src, 0, |_, _, _| Ok(()), &|_| false).is_err(),
                            "{src}"
                        );
                        let mut host = Recorder::default();
                        assert!(Language::default().eval(&src, &mut host).is_err(), "{src}");
                        assert!(host.0.is_empty(), "{src}: {:?}", host.0);
                    }
                }
            }
        }
    }
}

#[test]
fn conditional_redirect_cannot_introduce_a_missing_word_boundary() {
    for suffix in ["o>out", "o>>out", "x o>out"] {
        let source = format!("first\nif printf ok 2>&1{suffix} {{\n}}\n");
        let mut host = Recorder::default();
        assert!(language::check(&source, 0, |_, _, _| Ok(()), &|_| false).is_err());
        assert!(Language::default().eval(&source, &mut host).is_err());
        assert!(host.0.is_empty());
    }
}

#[test]
fn preview_keeps_comparison_operators_inside_quoted_command_paths() {
    for op in ["==", "!="] {
        for path in [
            format!(r#"'./case" {op} x/probe'"#),
            format!(r#""./case\" {op} x/probe""#),
        ] {
            for suffix in ["", " >> log"] {
                let cmd = format!("{path}{suffix}");
                let line = format!("if {cmd} {{");
                assert_eq!(
                    language::editing_command(&line),
                    Some((cmd.as_str(), false)),
                    "{line}"
                );
            }
        }
    }
}

#[test]
fn preview_does_not_offer_command_or_redirect_actions_for_comparisons() {
    for line in [
        r#"if "end\" == 'end\' {"#,
        "let n = 2 * 3",
        "let n = $m - 1",
        "if 1 > 0 {",
        "if $n - 1 > 3 {",
        "if $n < 3 {",
        "if n < 3 {",
        "if 2>0 {",
        "if $n + 2>0 {",
        "if cat < file {",
        "if true && cat 2>file {",
        "if 1-typo-2+3 > existing {",
        "if true && pwd > existing {",
    ] {
        assert_eq!(language::editing_command(line), None, "{line}");
    }
    for cmd in [
        "7-zip -2 o> out",
        "cat o>",
        "printf '>' o> out",
        "cat file 2>>errors",
        "pwd>>'x < y'",
        "pwd>>'x + 2>y'",
        "pwd>>'x + 1 == 2>y'",
        "pwd>>'x + 1 != 2>y'",
        r#"pwd>>"x + 1 == 2>y""#,
        r#"pwd>>"x + 1 != 2>y""#,
        r#""pwd">>'x + 1 == 2>y'"#,
        r#""pwd">>'x + 1 != 2>y'"#,
        r#""pwd">>"x + 1 == 2>y""#,
        r#""pwd">>"x + 1 != 2>y""#,
        r"pwd>>x\ +\ 1\ ==\ 2\>y",
        r"pwd>>x\ +\ 1\ !=\ 2\>y",
        "cat file 2>&1",
        "cat <<< $saved.stdout",
    ] {
        assert_eq!(
            language::editing_command(&format!("if {cmd} {{")),
            Some((cmd, false))
        );
    }
}

#[test]
fn preview_selects_the_same_command_as_the_evaluator() {
    for (statement, background) in [
        ("let x = rm -rf victim", false),
        ("let x = python3.12 -", false),
        ("let x=spawn rm -i victim", true),
        ("let x = (printf 'a)b' | cat).text()", false),
        (r"let x = (echo data >victim\).text\(\)).text()", false),
        ("for line in (cat data).lines() {\n}", false),
    ] {
        let (inner, capture) =
            language::editing_command(statement.lines().next().unwrap()).unwrap();
        assert!(capture);
        let mut host = Recorder::default();
        Language::default().eval(statement, &mut host).unwrap();
        assert_eq!(host.0[0], format!("capture {background}: {inner}"));
    }
}

#[test]
fn definitions_persist_across_inputs_and_errors_restore_local_bindings() {
    let mut lang = Language::default();
    let mut host = Recorder::default();
    lang.eval("let name = 'original value'", &mut host).unwrap();
    lang.eval("fn check name {\nshow $name\nshow $unknown\n}", &mut host)
        .unwrap();
    assert!(lang.function_names().any(|name| name == "check"));
    assert!(lang.eval("check 'local value'", &mut host).is_err());
    lang.eval("show $name", &mut host).unwrap();
    assert_eq!(host.0, ["local value", "original value"]);
}

#[test]
fn waits_only_when_requested_and_keeps_bytes_until_conversion() {
    assert!(Variables::default().bytes("missing").is_err());
    assert!(Variables::default().spread("missing").is_err());
    let mut script = Language::default();
    script.set_argv(vec![]);
    // The editor receives the name and kind, never the contents of argv.
    assert_eq!(
        script
            .bindings()
            .map(|(n, k)| (n.as_str(), k))
            .collect::<Vec<_>>(),
        [("argv", language::Binding::Data)]
    );
    script
        .eval(
            "for x in argv {\nshow $missing\n}",
            &mut Recorder::default(),
        )
        .unwrap();
    let mut lang = Language::default();
    let mut host = Recorder::default();
    let code = lang
        .eval(
            r#"
let later = spawn long | pipeline
let r = capture-now
if r.status == 12 {
    show $r.duration
    for row in r.lines() {
        show $row
    }
}
cancel later
"#,
            &mut host,
        )
        .unwrap();
    assert_eq!(code, 12);
    assert_eq!(
        host.0,
        [
            "capture true: long | pipeline",
            "capture false: capture-now",
            "wait 2: false",
            "123",
            " one two ",
            "",
            "wait 1: true"
        ]
    );
    for expr in [
        "show $r",
        "show $r.stderr",
        "let e = r.stderr.text()",
        "let e = r.json()",
    ] {
        assert!(lang.eval(expr, &mut host).is_err(), "{expr}");
    }
}

#[test]
fn malformed_blocks_never_start_commands_and_recursion_is_bounded() {
    let mut lang = Language::default();
    let mut host = Recorder::default();
    for source in [
        "run\nif true {\nrun",
        "run\n}",
        "run\nfor x of y {\n}",
        "fn again {\nagain\n}\nagain",
    ] {
        assert!(lang.eval(source, &mut host).is_err(), "{source}");
    }
    assert!(host.0.is_empty());
}
