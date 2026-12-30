# The rush scripting language

[日本語](../language.md) · [Documentation](README.md)

## Process command output one line at a time

Prefix a pipeline you tried at the prompt with `let result = ` to save its output and exit status together. Save the following as `files.rush` and run `rush files.rush`. To run from source, use `cargo run --bin rush -- files.rush`.

```text
let result = printf '%s\n' 'a b' 'c' | cat
if result.status == 0 {
    for file in result.lines() {
        printf '<%s>\n' $file
    }
} else {
    printf 'status: %s\n' $result.status
}
```

If `cat` succeeds, `result.lines()` splits standard output into lines and `for` assigns each line to `file` in turn. The script prints `<a b>` and `<c>` on separate lines. The space in `a b` stays inside a single argument to `printf`.

Remove `let result = ` from the first line and run just the pipeline to stream the output without saving it.

## Write statements and blocks

Write one statement per line. rush skips blank lines and lines whose first non-whitespace character is `#`, including a shebang on the first line. There are no inline comments, line continuations, or `;` separators between statements.

In this syntax outline, replace the placeholders with actual names, expressions, and statements:

```text
let name = expression
if command {
    statement
} else {
    statement
}
if value == value {
    statement
}
for name in array {
    statement
}
fn function_name parameter ... {
    statement
}
function_name value ...
```

Put a space before the opening `{` at the end of a block header. Close the block with `}` on a line of its own. For an alternative branch, write `} else {` on one line. Indentation is optional.

Variable and function names start with an ASCII letter or `_`. Subsequent characters can also be ASCII digits. You cannot name a function `let`, `if`, `else`, `for`, `fn`, `spawn`, `await`, `cancel`, or `return`. The prefix `try:` has a special meaning at the start of a statement, but `try` without the colon is a valid function name.

## Choose a branch and iterate over an array

When the condition is a command, `if` runs the first block if the exit status is zero. To compare values, put `==` or `!=` in the second word of the condition, with spaces on both sides, as in `if result.status == 0 {`. Comparisons accept scalar values such as numbers and strings. Type matters: the number `0` and the string `'0'` are different.

`for` visits array elements in order. It does not split strings on whitespace. Use a saved array with `for row in rows {`, or read and convert the input in one step with `for row in (cat data.json).json() {`.

Besides JSON arrays, you can iterate over the results of `.lines()` and `.paths0()`, the script arguments in `argv`, or the pipeline stages in `r.stages` and `r.statuses`. The [automation examples](automation.md) cover passing arguments, handling NUL-delimited filenames, checking how each stage ended, and checking syntax before execution.

## Know where a variable is visible

At the prompt, top-level variables and functions remain available across inputs in the same session. Another `let` in the same scope replaces the previous value.

A branch, each loop iteration, and each function call can read outer variables. If you define a variable with the same name inside one of these scopes, the outer value becomes visible again when you leave it. Blocks can nest up to 32 levels deep. At runtime, branches, iterations, and function calls share a limit of 32 active local scopes.

## Distinguish a value from a command in `let`

```text
let name = 'literal text'
let copy = $name
let result = printf '%s\n' $name | cat
let text = result.text().trim()
let data = (printf '%s' '{"field":"a b"}').json()
printf '<%s>\n' $text $data.field
```

- **Strings and integers:** Inside `'...'` or `"..."`, both `$` and `\` are literal. To include a quote character, enclose the string in the other kind of quote. Integers are signed 64-bit values.
- **Variables:** Use `$name` to copy a value. You can omit `$` if a dot immediately follows the name, as in `result.status` or `data.field`. In comparisons and function arguments, a bare name also refers to a variable.
- **Commands:** `let x = date` runs `date` rather than copying a variable named `date`. Apart from values and the special forms `spawn`, `await`, `cancel`, and `++` for concatenation, rush treats the right-hand side as a command and captures its result.

If a command name looks like a field reference, use parentheses to make your intent clear: `let x = (tool.exe)`. You can convert a result immediately with `(command).text()`. Parentheses cannot nest. Quote any argument that contains `)`.

## Pass values as arguments

In arguments to external commands, rush expands an unquoted, unescaped `$name` or `$data.field` only when it occupies **an entire word**. It passes `'$name'`, `"$name"`, and `pre$name` literally.

Even an empty string counts as one argument. Spaces, newlines, `|`, and `>` inside a value are not parsed again as command syntax. Arrays, objects, command results, byte sequences, and jobs cannot be passed directly as external command arguments. rush handles quoting and pipes itself, without automatically passing commands to another shell.

`$env.NAME` reads an environment variable passed to child processes. After you submit the line, `*` and `?` typed directly in arguments expand to matching filenames. Quoted or escaped words and values obtained by variable expansion are exempt. See [everyday settings and commands](daily.md) for details.

Function arguments follow the same quoting rules as string values in `let`. This holds for direct calls, captured calls, `spawn`, `stream`, and individual pipeline stages. For example, `show "end\"` passes four bytes ending in a backslash. External command arguments and redirection targets follow different escape rules. There, you can write the same four bytes as `'end\'`.

## Capture a command result

`let r = command` waits for completion and saves standard output and standard error as separate byte sequences. The first command does not inherit the caller’s standard input. Use `<` for a file or `<<<` for a byte sequence.

Capture accepts one pipeline of external commands or functions. You cannot use `&&`, `||`, or a trailing `&` directly in the capture expression. A function body can use `&&` and `||` even if it contains only one statement. Whether called directly, captured, spawned, or used with `stream`, the function runs the right-hand side only when the left-hand status calls for it. For example, a body of `false || printf ok` prints `ok` and returns status 0.

Standard output and standard error each have an 8 MiB capture limit, including with `spawn`. If either exceeds the limit, collecting the result fails. Use ordinary pipes or redirections for large or unending output.

## Inspect status and convert output

| Expression | Value |
|---|---|
| `r.status` | Exit status of the command or the final pipeline stage |
| `r.statuses` | Array of stage exit statuses in launch order |
| `r.stages` | Array of objects with `status` and `signal` for each stage, in launch order |
| `r.duration` | Elapsed time in whole milliseconds |
| `r.stdout`, `r.bytes()` | Standard output as bytes. Use `let n = r.bytes().len()` for the byte count |
| `r.stderr` | Standard error as bytes. Use `let err = r.stderr.text()` to convert it to a string |
| `r.text()` | Standard output as UTF-8, including trailing newlines. Append `.trim()` to remove surrounding whitespace and newlines |
| `r.lines()` | Array of UTF-8 lines without LF or CRLF endings. Preserves interior blank lines without adding an entry after a final newline |
| `r.paths0()` | Array of strings split at NUL after validating the entire input as UTF-8 |
| `r.json()` | Parsed JSON value. Access nested object fields with `data.user.name` |

You can also call `.text()`, `.lines()`, `.paths0()`, and `.json()` on byte sequences. Field access does not support JSON keys containing `.` or numeric indexing into arrays.

**A failed command is different from a failed conversion.** `let r = false` successfully assigns a result with a nonzero `r.status`. In contrast, `let bad = (printf nope).json()` fails because the output is not JSON, even though `printf` succeeds.

A conversion error, undefined variable, or syntax error stops evaluation of the current input. rush checks block structure before execution, but runtime errors do not undo earlier work.

## Define a function and pass it a job’s output

```text
fn show label value {
    printf '%s: %s\n' $label $value
}
let job = spawn printf '%s' 'a b' | cat
let result = await job
let text = result.text()
show 'output' $text
```

Here `spawn` starts the pipeline and `await` waits for it to finish. The script converts standard output to a string and passes it to `show`, which prints `output: a b`.

Define functions at the top level before calling them. Separate argument values with spaces and supply one per parameter. A function takes precedence over an external command of the same name. You can call it as a standalone statement or an `if` condition. Even functions with multiple statements can be captured or used as pipeline stages.

`return` leaves the innermost function with status 0. Use `return 0` through `return 255` to specify a status. State changes inside a pipeline do not propagate to the parent shell. See [combining functions and commands](composition.md) for array expansion with `...$name`, concatenation with `++`, stopping on failure with `try:`, and reading output incrementally with `stream`.

## Wait for or cancel a job

`let job = spawn command` stores a job without waiting for it to finish. Collect each job exactly once using one of these forms:

- `let r = await job` waits for completion and returns the result.
- `let r = cancel job` sends SIGKILL to the running process group and returns the result. If the final stage dies from that signal, `r.status` is `137`.

As standalone statements, `await job` and `cancel job` return only the exit status without displaying captured output. To manage jobs interactively without capturing output, use `&` and `jobs`.

## Handle interruptions and exit statuses

If Ctrl+C (SIGINT) terminates a foreground command in an interactive session, rush stops evaluating the current input and returns to the prompt. It skips the rest of the function, subsequent iterations, and the right-hand side of `&&` or `||`. An interrupted `let` leaves the previous value intact. An external command that simply exits with status `130` without receiving a signal counts as an ordinary nonzero exit.

Normally, rush returns the exit status of the last statement it ran. A successful assignment, a function definition, or an empty block returns `0`. `exit` stops further execution even inside a function or loop.

Related: [Design principles](design.md) · [Examples and regression tests](../../tests/language.rs)
