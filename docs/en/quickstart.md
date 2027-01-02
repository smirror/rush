# rush

[日本語](../../README.md) · [Documentation](README.md) · [Roadmap](roadmap.md)

rush is a Unix shell written in Rust. Start with a command at the prompt, then use the same pipeline in a script. Ordinary pipes stream bytes. When you need the result later, put `let` in front of the command to capture it in a variable.

## Try it out

On macOS or Linux, install stable Rust and Cargo. From the repository root, run the following command. You don't need to change your login shell.

```sh
cargo run
```

When you see `rush 🙂 %> `, enter this line:

```text
printf '%s\n' 'a b' c | sort | cat
```

You'll see `a b` and `c` on separate lines. To process the output one line at a time, enter the following block. The `... ` prompt means rush is waiting for the next line.

```text
let result = printf '%s\n' 'a b' c | sort | cat
if result.status == 0 {
    for item in result.lines() {
        printf '<%s>\n' $item
    }
}
```

```console
<a b>
<c>
```

The space in `a b` stays inside a single argument. You can read the captured result again without running the pipeline a second time.

Save the block starting with `let` as `example.rush`. Type `exit` or press Ctrl+D on an empty line to leave rush. From your original shell, run:

```sh
cargo run -- --check example.rush
cargo run -- example.rush
```

The first command checks syntax without running the script. The second runs it.

`rush --help` shows usage and `rush --version` prints the version. As the first argument, either option skips `~/.rushrc` and runs no script, even with extra arguments. To run a file with either name, use `rush ./--help` or `rush ./--version`. After a script name, both options pass through unchanged in `argv`.

## At the prompt

| Task | How to do it |
|---|---|
| Preview a change | Type `chmod 755 src` to see the intended permission change. To discard the example, press **Ctrl+U instead of Enter**. |
| Capture a pipeline | On a supported external command line, press Alt+L to add `let r = `. Press it again to undo the edit. |
| Find a failed stage | Run `false \| cat`, then `flow`. The first stage failed even though the last one succeeded. |
| Manage a job | Run `sleep 10 &` and use `jobs` to find its number. If it's job 1, run `fg 1` to bring it to the foreground. |

rush reads `~/.rushrc` for interactive settings and saves history to `~/.rush_history`. Turning off suggestions does not disable history. Keep secrets out of command lines. The guides are available in English; many prompts and diagnostics in rush itself are in Japanese.

## Stop and resume jobs

- Press Ctrl+Z to suspend a foreground job. Check its number with `jobs`. For job 1, use `bg 1` to resume in the background or `fg 1` to bring it to the foreground.
- `wait 1` waits for job 1 to finish. At an interactive prompt, Ctrl+C interrupts the wait without terminating the job. Check `jobs` and wait again if needed.
- Interrupting a foreground command with Ctrl+C also stops the current function or loop and returns you to the prompt. Jobs started explicitly with `&` or `spawn` in a script run in separate process groups.

Use built-ins such as `cd`, `jobs`, `fg`, `bg`, `wait` and `exit` on their own. They don't support pipelines or redirection.

## Differences from other shells

- Use familiar operators such as `|`, `>`, `2>&1`, `&&` and `||`. A pipeline's exit status comes from its last stage.
- Write `$name` as a whole argument to pass its value. `"$name"` passes the literal string `$name`. Use `...$name` to pass each array element as a separate argument.
- rush is not a POSIX shell. Run existing scripts with their intended interpreter, for example `sh script.sh`. To migrate a script, review the diff produced by [rush-migrate](migration.md).

## Where to go next

- [Settings](daily.md) · [Previews and completion](live.md) · [Interactive editing](interactive.md)
- [Scripts with arguments](automation.md) · [Functions and pipes](composition.md) · [Language reference](language.md)
- [Comparing output and images](workspace.md) · [Design](design.md) · [Testing and packaging](distribution.md)

The initial implementation drew on [rust_zero](https://github.com/ytakano/rust_zero).
