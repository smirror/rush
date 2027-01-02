# Turn an interactive pipeline into a reusable function

[日本語](../composition.md) · [Documentation](README.md)

## Use the same result twice

Prepare four files named `a b`, `c`, `d`, and `e`. Give each file three lines, `b`, `a`, and `a`, in that order, with an LF after the last line too. In an interactive session, make a list of filenames and sort the combined contents:

```text
let files = (printf '%s\n' 'a b' c d e).lines()
cat ...$files | sort
```

Move the pipeline unchanged into a function called `gather`. Save this as `report.rush`:

```text
fn gather files {
    cat ...$files | sort
}
let r = gather argv
uniq <<< $r.stdout
wc -l <<< $r.stdout
```

Check the syntax, then run the script with the filenames as arguments:

```sh
cargo run --bin rush -- --check report.rush
cargo run --bin rush -- report.rush 'a b' c d e
```

The output is three lines: `a`, `b`, and `12`. There may be spaces before the number. In an interactive session, define the same function and use `let r = gather files` to reuse the earlier list.

`r.stdout` holds the sorted output. Without running `cat` or `sort` again, you can use `uniq` to display distinct lines and `wc -l` to count all lines, including duplicates. The pipeline takes its exit code from the last stage, `sort`. If `cat` must also succeed, check `r.statuses` before using the result.

## Call a function by name

Write the function name directly. Arguments are passed as values. A defined function takes precedence over an alias or external program with the same name.

```text
fn echo value {
    printf 'local:%s\n' $value
}
echo 'two words'
let r = echo 'two words'
printf '%s' $r.text()
```

Both calls produce `local:two words`. To run the external program, specify a path such as `/bin/echo`.

Whether the body is a single external pipeline or several statements, you can get the result with `let`, `spawn`, or `stream` (described below). Functions can also call other functions.

### Aliases and builtins

Scripts don't load interactive settings. You can define an alias with a literal command string such as `alias say='record "two words"'`. You can't use `alias $spec` to reinterpret a variable's value as a command. Instead, `alias say record $label` registers `$label` as one argument even if it contains spaces.

- Calling a function through an alias is an error. rush won't fall back to an external program with the same name.
- Alias definitions can't contain list expansion or redirections, including `<<<`. Supply input at the call site instead, as in `readit <<< @rows`.
- You can't capture builtins such as `exit`. An explicit path such as `./exit` names an external program. Write `session save` and `session restore` directly, not through aliases.
- The `await` and `cancel` job operations take precedence over aliases with those names.

### Pin a result with `pin`

Every stage inside `pin` must be an external command. You can't use `await` or `cancel` there. Naming a function raises an error rather than running an external program of the same name. Use `pin-from` to pin bytes you've already obtained from a function.

You can expand an array in the external command's arguments, as in `pin p cat ...$files`. Neither array expansion nor a glob can supply the pin name `p` or command name `cat`. This applies even to a one-element array and when an alias supplies `pin` or `pin p`.

Because an alias can change the command or its leading arguments, rush checks this at runtime, not during `--check`. For example, after `alias save pin`, `save ...$argv` is an error. After `alias pin printf`, however, `pin ...$argv` follows the argument rules for external commands.

## Read the command preview

The preview identifies what a name refers to without executing the function body. A call alone doesn't determine what input the function will use, so the preview shows `stdin=不明` (unknown) when capturing a function.

If dynamic arguments could change the options, the preview won't assume whether a command appends or overwrites, or whether the next stage will receive JSON. Quoted `'...$opts'` is a literal, not an expansion.

- `tee --append` appends on implementations that support long options. If the preview can't interpret the options, it marks the write mode as unknown.
- In `git -C status reset --hard`, `status` is the directory argument to `-C`. The subcommand is `reset`, so the preview warns that the command discards changes.
- `sort -o out data` and `uniq data out` write to files. The preview doesn't indicate that their results go to standard output.
- Unlike `grep -r`, `rg -r` doesn't use `-r` for recursion. The preview leaves the effect of `rg -r` unspecified.
- For `tail -F` and `tail --follow`, the preview indicates that the command follows updates and waits.
- `gzip -t` checks integrity. With unknown options, the preview doesn't assume normal compression or file changes.

When you edit multiple lines with Ctrl+J or have earlier lines in an unfinished block, those lines could change how names resolve. The preview doesn't execute them. It marks the current line's target, effects, type, and input as unknown.

## Expand an array into arguments

Write `...$files` as a separate, unquoted argument to pass each array element as one argument. You can use `argv`, the results of `.lines()` and `.paths0()`, and JSON arrays of scalars. Quoted `'...$files'` is a literal string.

- An empty string becomes one empty argument. An empty array is an error so the command won't unexpectedly wait for standard input.
- Array or object elements and strings containing NUL are errors. If the arguments exceed the OS limit, rush won't split them across multiple invocations.
- rush doesn't reinterpret values as globs, variables, or operators. External programs can still interpret filenames as options. Use `--` where supported or prefix filenames with `./`.

JSON `null` remains a typed value in comparisons and function parameters. It differs from the string `"null"` (one argument containing `null`), `""` (one empty argument), and a missing key (a lookup error). If `$x` is `null` or any element of `...$pairs` is `null`, argument expansion fails at runtime. rush doesn't skip the element, launch the command, or truncate its output file. `--check` checks syntax only.

To pass `null` as text, explicitly join it with an empty string using `++`:

```text
let data = (printf '%s' '{"value":null,"text":"null","empty":""}').json()
let label = ++ '' $data.value
printf '<%s>\n' $label $data.text $data.empty
```

This prints `<null>`, `<null>`, and `<>` on separate lines.

## Join strings

In `let x = ++ 'string' $value ...`, `++` joins values without inserting a separator. Separate the operands with spaces. They can be quoted strings, integers, or scalar references beginning with `$`.

```text
let label = 'two words'
let option = ++ '--name=' $label
let path = ++ 'out/' $label '.json'
printf '<%s>\n' $option $path
```

No external program runs. Spaces and trailing newlines in the values are preserved. Both `pre$value` and `"$value"` stay literal rather than expanding the variable.

## Pass bytes to standard input

`<<<` pipes bytes **without adding a newline** or creating a temporary file. Use `<<< $r.stdout`, `<<< $r.stderr`, a byte variable such as `<<< $raw`, or a pin such as `<<< @rows`. This differs from the file-path forms `<` and `@file:rows`.

Use `<<<` only once, on the first stage. You can't combine it with `< file` or an incoming pipe. Capture limits are 8 MiB each for standard output and standard error, and the pin limit is 4 MiB. Use a regular `|` if you don't need to keep the result.

### When a reader exits or you interrupt a command

A process started directly by rush can exit before a descendant starts reading the standard input it inherited. Delivery continues until all bytes have been sent, the reader closes the pipe, or an interrupt occurs. If the reader keeps the pipe open without reading, delivery waits just as it would with a regular pipe.

When a pipeline using capture or `<<<` runs in its own process group, rush adds one internal process to keep the group alive until the last pipe used for sending or receiving closes. Ctrl+C forcibly terminates the group and ends the wait even if a descendant ignores interrupts and keeps a pipe open.

Ordinary synchronous commands in scripts share the parent's process group. In that case rush doesn't use a helper or forcibly terminate the shared group.

## Stop on failure

```text
for file in argv {
    try: test -f $file
    wc -l < $file
}
```

`try:` checks the final exit code of the following command, function call, or conditional command list. A nonzero result reports the line number and exit code and stops **the entire current input**. If `test -f` fails here, neither `wc` for that file nor the next iteration runs. A failed `try:` inside a foreground function called directly also stops its caller. Noninteractive execution ends with that code; an interactive session returns to the prompt. Earlier writes aren't undone.

- `try: false || true` continues because the final result is success. `try: yes | head -n 1` checks the last pipeline stage.
- Don't put `try:` on an assignment. `&` only launches a command; it doesn't check the outcome. Syntax and value conversion errors exit with code 2.
- Quoting and escaped trailing spaces work as in ordinary execution. Only ASCII spaces and tabs separate words. Other whitespace, such as a full-width space, is part of the word.

The colon is required. Plain `try` isn't a control construct, so it can still name a function, as in `fn try x`. Function names can't be `let`, `if`, `else`, `for`, `fn`, `spawn`, `await`, `cancel`, or `return`.

### Check a job's result

Use `try: await job` to wait for a job and check its result. On failure, rush writes the job's standard error bytes to standard error exactly once, then reports the line number and exit code. If the bytes don't end in LF, rush adds a separating LF before the diagnostic. It doesn't display the job's standard output.

If `await job` supplies the final result of a function named `wrap`, the caller gets the same diagnostic and exit code with `try: wrap job`. If a later statement replaces the exit code, the earlier diagnostic isn't included.

This diagnostic doesn't appear on success or for an ordinary `await job` without `try:`. Use `let r = await job` to keep both output streams as values.

## Return from a function and pipe its output

```text
fn upper {
    tr a-z A-Z
    return 23
}
let converted = printf 'a b' | upper | cat
cat <<< $converted.stdout
for status in converted.statuses {
    printf ':%s' $status
}
```

The output is `A B:0:23:0`. Although `upper` exits with code 23, the pipeline succeeds because the final `cat` succeeds.

`return` exits the function with code 0. `return N` uses a decimal exit code from 0 to 255. Both leave any branches or loops inside the function, but the caller continues. To stop the caller on a nonzero result, write `try: upper`.

`return` doesn't write a value to standard output. Use `printf` or another command to emit data. To call an external program named `return`, specify its path.

### When a function runs as a separate stage

A function at the start, middle, or end of a pipeline runs as a separate stage. So does a call with redirection or a captured function with multiple statements.

A child process of the same rush executable runs the stage, not another shell. It uses the parent's variables, function definitions, aliases, settings, and pinned data as they were at call time. It doesn't build code from arguments or data.

- Each function stage has one exit code. If you capture a standalone call to a function wrapping just one external pipeline, you can still inspect the exit codes of its individual stages.
- Unlike an ordinary standalone call, `cd`, alias changes, and `exit` in a separate stage don't affect the parent shell. File writes and other external effects persist. The child can't use `await` or `cancel` on the parent's jobs.
- If a single foreground function call has redirection but no pipe or capture, a failed `try:` inside it still stops the caller with the original exit code. The diagnostic follows standard error redirection and appears only once, even with an outer `try:`. Pipelines use the last stage’s status, captures save the result, and background launches don’t wait for it.
- The cost of creating a stage depends in part on the amount of variable and pinned data in memory. For large inputs, use a pipe or `stream` as described next rather than storing everything in a variable.

## Process one item at a time

```text
for line in stream lines cat report.txt {
    printf '<%s>\n' $line
}
for path in stream paths0 git ls-files -z {
    printf '%s\0' $path
}
```

`stream lines` splits on LF and removes a CR immediately before the LF. `stream paths0` splits paths on NUL. Both yield a final unterminated item and don't add an extra item after a trailing delimiter.

Input must be UTF-8. Each item can contain up to 1 MiB, excluding the delimiter but counting any CR that gets removed. Processed items aren't retained. If the reader is slow, the producer waits when the pipe fills.

With streaming, the loop starts before the full result is available. If a later item is malformed or the producer fails, the effects of earlier iterations remain. A nonzero producer exit stops the entire input with that code. A failed `try:` in the loop body, a conversion error, or Ctrl+C stops and reaps the producer.

### Standard input and process groups

The producer runs in its own process group. Its standard input defaults to null, and it inherits standard error from the parent. One internal rush process keeps the group alive while streaming. Even if the producer exits first, rush can interrupt descendants in the same group that still hold the pipe open. Processes that move to another group or session are outside its reach.

In an interactive session, rush stays in the foreground. Synchronous commands in the loop body run in a group separate from both the shell and the producer, with or without capture or `<<<`. They don't inherit terminal input. Use `<` or `<<<` to supply input if needed. Ordinary commands in the body do inherit non-terminal standard input.

On interruption, rush also interrupts the body before reaping the producer. Neither the producer pipeline nor synchronous pipelines in the body can resume with `fg`. If even one stage is suspended, rush interrupts and reaps that pipeline so other stages don't wait indefinitely to read or write.

### Read delimited bytes

`stream bytes` splits on LF and `stream bytes0` on NUL. Each yields one byte sequence at a time without its delimiter. Empty items, end-of-input handling, and the 1 MiB limit work as in the text modes. Unlike text modes, these modes preserve CR and don't decode UTF-8.

`$b.len()` gives the byte count. Byte sequences aren't implicitly converted to command arguments. Pass them with `<<< $b`.

### Read large outputs without delimiters

`stream chunks` yields available data immediately, 1 to 65,536 bytes at a time. It doesn't store the full input, even when it exceeds 8 MiB. Empty input produces no iterations.

For example, put `input.bin` in a fresh working directory. This loop reads it once and writes two files: the original bytes and a copy with only lowercase English letters converted to uppercase.

```text
for chunk in stream chunks cat input.bin {
    try: cat <<< $chunk >> original.bin
    try: tr a-z A-Z <<< $chunk >> upper.bin
}
```

`>>` appends. Running the example again with existing output files keeps the previous results. A failed write doesn't roll back bytes already written.

Chunk boundaries vary and can fall inside a character or line. Each iteration launches external commands, so a regular pipe costs less for a single output path. For a global sort or aggregation, process the data as one stream rather than working chunk by chunk. Ordinary capture still has an 8 MiB limit each for standard output and standard error.
