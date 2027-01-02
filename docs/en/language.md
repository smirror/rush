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

An `if` condition can compare two values or test whether a command exits with status zero. **In the condition header, standalone `>` and `<` always compare values. Use `o>` to save standard output.**

```rush
let n = 3 + 2 * 4
if $n - 1 > 5 {
    printf 'large\n'
}
if pwd o> out {
    printf 'saved\n'
}
```

- **Arithmetic:** Put spaces around operators on the right of `let` or on either side of a comparison. `*`, `/` and `%` take precedence over `+` and `-`. Operators of equal precedence run left to right. Calculations use signed 64-bit integers and division truncates toward zero. Overflow and division by zero are errors. To start a calculation with a variable, write `let m = $n - 1`. `1-typo` is one word, not subtraction.
- **Comparisons:** `==` and `!=` compare scalar values including their types, so `0` differs from `'0'`. Compare integers with `>`, `>=`, `<` or `<=`. The left side of `>` or `<` can be a bare variable name if defined, as in `if n < 10 {`. Start the left side of `<=` with an integer or a variable prefixed with `$`, as in `if $n <= 10 {`. To compare command output, save it with `let saved = (printf x).text()`, then test `if saved == 'x' {`.
- **Redirection:** In an `if` condition header, `<` and `2>` never redirect. Where a numeric operand is expected, rush reads `2>` as the integer `2` followed by the comparison operator `>`, so `if 2>0 {` is valid. `1>` doesn't redirect in a condition header either. To compare the integer `1`, put spaces around the operator, as in `if 1 > 0 {`; `if 1>0 {` is an error. The operators `>>`, `2>>`, `2>&1` and `<<<` work as before, and `1>>` appends like `>>`. At the start of a word, `o>` overwrites and `o>>` appends. Change `if pwd > out {` to `if pwd o> out {`. This also applies after pipes and `&&`, as in `if true && pwd o> out {`. Quote a literal argument as `'o>'`. Redirects outside condition headers, including in block bodies, are unchanged. `printf '%s' o>out` writes the argument `o` to the file `out`.

Both `--check` and normal execution reject commands such as `if grep -E ^[[]ERROR[]] < $input 2>$err {` before running the first statement. Use `if cat $input | grep -E ^[[]ERROR[]] 2>>$err {` instead. To find lines like `ERROR: message`, use `if cat $input | grep -E ^[[:upper:]]+[:] 2>>$err {`. In both examples, `2>>` appends standard error from `grep` to `$err` rather than overwriting the file.

A comparison must span the entire condition header. The same pre-execution checks reject `if n!=0 {`, `if $n == 1 && $m == 2 {` and `if [ $n > 0 ] {`. After `&&`, `||` or a pipe, don't add a comparison such as `probe + 1 == 2`; nest `if` blocks instead. Ordinary test commands such as `if [ /tmp != /usr ] {` still work. Quote a comparison operator used as an argument, as in `'=='`. Use a path for a command that shares a name with a variable, as in `if ./n o> out {`. Hyphens in names and options still work, as in `if 7-zip -2 o> out {`.

A function can read its caller's variables. In a function's conditions, rush therefore treats the name of every `let` binding, function parameter and loop variable in the script as a variable, regardless of definition order. At the prompt, you can also create a variable after defining a function. Before running each input, rush rechecks the functions it can call, including indirect calls.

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

Variables hold only values. rush never runs the contents of a variable as a command or function. Writing `$name` or `@pin` where a command name belongs, as in `$name arg`, is an error, including inside a pipeline or after `spawn`. The same applies to the command name you pass to `pin` or `alias`. To give a command a short name, use `alias` or a function. To run an external command named by an environment variable, pass it to `env`, as in `env $env.EDITOR memo.txt`.

If a command name looks like a field reference, use parentheses to make your intent clear: `let x = (tool.exe)`. You can convert a result immediately with `(command).text()`. Parentheses cannot nest. Quote any argument that contains `)`.

## Pass values as arguments

In arguments to external commands, rush expands an unquoted, unescaped `$name` or `$data.field` only when it occupies **an entire word**. It passes `'$name'`, `"$name"`, and `pre$name` literally.

Even an empty string counts as one argument. Spaces, newlines, `|`, and `>` inside a value are not parsed again as command syntax. Arrays, objects, command results, byte sequences, and jobs cannot be passed directly as external command arguments. rush handles quoting and pipes itself, without automatically passing commands to another shell.

Unquoted `$env.NAME` reads the current session environment (including `export` and `unset`) in assignments, comparisons, and arguments to functions and external commands. It takes precedence over a variable named `env`; `$env` alone still reads that variable. An unset name is an error. An empty value is valid, and even a value containing spaces or `*` stays one literal string. `'$env.NAME'` is literal.

After you submit the line, `*` and `?` typed directly in arguments expand to matching filenames. Quoted or escaped words and values obtained by variable expansion are exempt. See [everyday settings and commands](daily.md) for details.

Function arguments follow the same quoting rules as string values in `let`. This holds for direct calls, captured calls, `spawn`, `stream`, and individual pipeline stages. For example, `show "end\"` passes four bytes ending in a backslash. External command arguments and redirection targets follow different escape rules. There, you can write the same four bytes as `'end\'`.

## Redirect output to a file

In ordinary commands, `>` and `1>` overwrite a file with standard output, while `>>` and `1>>` append to it. `2>` and `2>>` overwrite or append standard error, and `2>&1` sends standard error to the current destination of standard output. Multiple redirects apply in the order written. `1` or `2` is part of a redirect only when it is unquoted, unescaped, at the start of a word, and followed by `>`. The `1` or `a1` in `echo x 1 >f`, `echo x '1'>f` and `echo a1>f` is an argument.

Forms such as `3>`, `0<`, `10>>`, `>&2`, `&>` and `&>>` are not supported. Both `--check` and normal execution report an error before launching the command or creating or changing a file. In an `if` condition header, `1>0` is not a valid comparison; write it with spaces, as `1 > 0`. `2>0` is a valid comparison. Use `o>` in a header to overwrite a file with standard output.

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

`return` leaves the innermost function with status 0. Use `return 0` through `return 255` to specify a status.

`&&` and `||` short-circuit as usual. A foreground function call without a pipe, redirection, or capture runs just as it does on its own: `cd` changes the caller’s directory, and `exit` or a failed `try:` stops the caller. A nonzero `return` can trigger the right-hand side of `||`. State changes in a pipeline or redirected call stay local.

See [combining functions and commands](composition.md) for array expansion with `...$name`, concatenation with `++`, stopping on failure with `try:`, and reading output incrementally with `stream`.

## Wait for or cancel a job

`let job = spawn command` stores a job without waiting for it to finish. Collect each job exactly once using one of these forms:

- `let r = await job` waits for completion and returns the result.
- `let r = cancel job` sends SIGKILL to the running process group and returns the result. If the final stage dies from that signal, `r.status` is `137`.

As standalone statements, `await job` and `cancel job` return only the exit status without displaying captured output. To manage jobs interactively without capturing output, use `&` and `jobs`.

## Handle interruptions and exit statuses

If Ctrl+C (SIGINT) terminates a foreground command in an interactive session, rush stops evaluating the current input and returns to the prompt. It skips the rest of the function, subsequent iterations, and the right-hand side of `&&` or `||`. An interrupted `let` leaves the previous value intact. An external command that simply exits with status `130` without receiving a signal counts as an ordinary nonzero exit.

Normally, rush returns the exit status of the last statement it ran. A successful assignment, a function definition, or an empty block returns `0`. `exit` stops the current shell, even inside a function or loop. Its argument must be an integer from 0 through 255; any other value is an error. Without an argument, it uses the previous exit status.

Related: [Design principles](design.md) · [Examples and regression tests](../../tests/language.rs)
