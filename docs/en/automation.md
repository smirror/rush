# Turn an interactive command into a script

[日本語](../automation.md) · [Documentation](README.md)

Capture a command with `let` and you can use the same output twice: once to display a table and again to process each row. Try it on one file at the prompt, then turn it into a script that takes filenames as arguments.

## Capture output before you run the command

Save the following as `June sales.json`:

```json
[{"name":"A B"},{"name":"猫"}]
```

1. At the rush prompt, type `cat < 'June sales.json'` and press **Alt+L before Enter**. You can also press Esc followed by a lowercase `l`.
2. When the line changes to `let r = cat < 'June sales.json'`, press Enter to run it. Pressing Alt+L again before Enter restores the original line.
3. Run `pin-from rows r.stdout` to name a copy of standard output `rows`. Then run `table rows json`. The `name` column shows `A B` and `猫`.

You cannot recover output that a previous command already sent to the terminal. You can recall the line from history and press Alt+L, but pressing Enter runs the command again.

## Pass filenames as script arguments

Save this as `report.rush`:

```text
for file in argv {
    let r = cat < $file
    if r.status == 0 {
        pin-from rows r.stdout || exit 1
        table rows json || exit 1
        for row in r.json() {
            printf '%s\n' $row.name
        }
    } else {
        exit $r.status
    }
}
```

From the repository root, check the syntax and then run the script:

```sh
cargo run --bin rush -- --check report.rush
cargo run --bin rush -- report.rush 'June sales.json'
```

After the table, the script prints `A B` and `猫` on separate lines. Pass several filenames to process them in order. The script runs `cat` only once per file. The table displays at most 20 rows and 8 columns, but the loop over `r.json()` processes every element of the original array.

`argv` is an array of the arguments after the script name. With no arguments, the array is empty and the loop never runs. If any argument is not valid UTF-8, rush stops before the first statement. Scripts do not load the interactive settings in `~/.rushrc`.

Quote arguments in the calling shell to protect spaces or characters such as `*`, as in the filename above. Once rush receives the arguments, it preserves empty strings, newlines, and leading hyphens. It does not reinterpret `*`, `@name`, or `>` in the value of `$file` as syntax.

## Avoid showing stale data after a failure

The script stops at the first failure rather than moving on to the next file:

- **Reading the file:** `let` saves a result even if `cat` fails. The script checks `r.status` and exits with that status if it is nonzero.
- **Pinning the output:** `pin-from` replaces `rows` only if the copy succeeds. On failure, the previous contents remain, so `|| exit 1` stops the script before it can display the wrong table.
- **Displaying the table:** `table` requires UTF-8 input no larger than 256 KiB. If the input is too large, the JSON is invalid, or the table otherwise fails, `|| exit 1` stops the script before the row loop.

`pin-from NAME r.stdout` copies bytes from a result obtained with `let` or `await` without rerunning the command. Use `r.stderr` for standard error, or `raw` for a byte sequence saved with `let raw = r.bytes()`. Omit the `$` in both cases. You can pin output even after a nonzero exit. Copying it does not change `r.status`.

`pin-from` shares the [workspace pin](workspace.md) limit of 16 entries, up to 4 MiB each. Run `session save` to keep pins for another session.

## Read commands from standard input

With no script path and non-terminal standard input, rush runs one line or complete block at a time without waiting for the entire input. Diagnostic line numbers start over for each unit. Earlier effects remain if a later unit fails.

A failed `try:` stops the rest of the input. Plain `false` and `try: false || true` both allow execution to continue. At an interactive terminal (including a PTY), a failed `try:` returns to the prompt.

rush may read ahead. If child processes need standard input, run a script file rather than sharing the command stream.

## Check syntax without running the script

`rush --check FILE` checks block structure, expressions, pipelines, and redirections. It also checks branches that might never run and functions you never call. For example, `let r = true && printf done` fails the check because `let` requires a single pipeline.

Pass one regular UTF-8 file. The final component of its path must not be a symbolic link. The exit status is `0` for valid syntax, `2` for a syntax error, or `1` if the check cannot run, for example because the file cannot be opened.

The check starts no commands. It does not verify variable or alias definitions, types, command availability, path validity, or whether execution will succeed. During an actual run, an error does not undo earlier work.

The interactive editor applies the same syntax check to blocks continued with Enter and lines inserted with Ctrl+J. It closes unfinished blocks only for the check. It skips the check if the input exceeds a preview limit, such as 4,096 bytes for the entire input.

## Use capture and completion while editing

**Alt+L** adds or removes `let r = ` on a single line containing one pipeline of external commands. It preserves the original arguments and can remove a prefix you typed yourself. A successful assignment replaces any previous value of `r`.

Alt+L leaves the line alone if it contains `&&`, `||`, a trailing `&`, builtins, or functions. It also skips ambiguous expressions and lines with trailing whitespace. It will not add `let r = ` if the line exceeds the preview’s 96-token explanation limit.

During capture, the first command reads from `null` by default. Use `<` to read from a file as in the example. Standard output and standard error each have an 8 MiB capture limit. An ordinary pipe does not capture a result automatically.

**Tab** offers completions based on the cursor position:

| Input | Suggestions |
|---|---|
| `table ` | Pin names |
| `flow ` | Execution record numbers |
| `await `, `cancel `, `try: await ` and similar forms | Variables for jobs whose results you have not collected |
| `let x = r.` | Result fields and conversions |
| `pin-from copy r.` | `stdout` and `stderr` |

Completion uses established top-level names and types without reading the saved output. In these positions, it does not fall back to filenames if nothing matches. Starting rush with `RUSH_NO_PREVIEW=1` disables the preview and these shortcuts.

## Find a failure earlier in a pipeline

```text
let r = false | cat
flow
for stage in r.stages {
    let signal = ++ '' $stage.signal
    printf 'status=%s signal=%s\n' $stage.status $signal
}
```

Here `false` fails but `cat` succeeds. In launch order, `r.statuses` is `[1, 0]`, while `r.status` is the final stage’s `0`. Even if the upstream `yes` stops early in `yes | head -n 1`, `&&` and `||` still use the final stage’s status.

Use `r.stages` to distinguish a normal exit from termination by a signal. Each stage’s `signal` is `null` for a normal exit or the signal number otherwise. For a signal, the stage’s `status` and the corresponding entry in `r.statuses` are 128 plus the signal number.

Use `flow` to inspect the [execution record](interactive.md) directly. It shows each process’s outcome as `[exit 1]`, `[exit 0]`, or `[signal N]`. `[未回収]` means rush has not yet collected that stage’s exit notification. This is separate from the whole-job state shown by `timeline`.

## Handle filenames containing newlines

```text
let files = git ls-files -z
for path in files.paths0() {
    printf '%s\0' $path
}
```

`git ls-files -z` separates filenames with NUL rather than a newline. Calling `.paths0()` on a result or byte sequence splits standard output or the supplied bytes at NUL, preserving spaces and newlines within each name. Empty output yields no entries, and a trailing NUL adds no extra entry.

If even one name is not valid UTF-8, conversion fails before the loop starts rather than substituting characters. To pass arbitrary bytes unchanged, use an ordinary `|` or pin the data and pass `@file:NAME`. To keep an external command from treating a leading hyphen as an option, put `--` before the filenames if the command supports it.

For more on conditions and command results, see the [scripting language](language.md).
