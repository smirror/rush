# Migrating sh and zsh scripts to rush

[日本語](../migration.md) · [Documentation](README.md)

`rush-migrate` is a standalone tool that converts a subset of sh and zsh syntax to rush. It never runs or modifies the input script.

## Review the diff before saving

First compare `hello.sh` with the proposed conversion. If the diff looks right, use `--emit` to save the result to **a different file**, then run it with rush.

```sh
cargo run --bin rush-migrate -- hello.sh
cargo run --bin rush-migrate -- --emit hello.sh > hello.rush
cargo run --bin rush -- hello.rush
```

The built command takes the form `rush-migrate [--emit] <FILE|->`. Use `-` to read standard input. By default, the tool writes a diff to standard output. With `--emit`, it writes only the rush script.

**Never redirect `>` to the input file.** The calling shell will empty it before `rush-migrate` can read it.

## Pass a value containing spaces as one argument

Suppose `hello.sh` contains:

```sh
#!/bin/sh
name='hello world'
printf '<%s>\n' "$name" | cat
```

With `--emit`, you get the following script. If the input has no shebang, the tool adds one at the top.

```text
#!/usr/bin/env rush
let name = 'hello world'
printf '<%s>\n' $name | cat
```

The rush equivalent of sh's `"$name"` is an unquoted `$name`. When `$name` occupies a whole argument, rush expands the variable without splitting its value at spaces. Even an empty string counts as one argument. Running this example prints one line: `<hello world>`.

In both sh and zsh, you can use `"$name"` or `"${name}"` for a variable assigned earlier in the same script. Each form must occupy a whole argument. Operations such as `${name:-default}` are unsupported. Single-quoted `'$name'` stays literal.

## What the tool can convert

- Use UTF-8 with LF line endings. Blank lines and full-line comments are allowed. Supported sh shebangs are `#!/bin/sh`, `#!/usr/bin/sh`, and `#!/usr/bin/env sh`, without options.
- Put one simple command with a fixed name, pipeline, conditional command list, or single assignment on each line. Arguments must be simple words or strings enclosed entirely in single or double quotes. Trailing comments and builtins such as `cd`, `exit`, and `export` are unsupported.
- The tool quotes arguments starting with `@` so rush won't treat them as references to pinned results. Both sh and zsh inputs reject command names that conflict with rush builtins such as `pin`, `image`, `compare`, and `session`.
- Use `name='string'` or `name="string"` with no expansions on the right. Names consist of ASCII letters, digits, and `_`, starting with a letter or `_`.

Use local variables that aren't exported. The tool rejects some special names such as `PATH`, but it doesn't check for conflicts with environment variables on the target system or for differences between sh builtins and external commands. Review the commands and arguments before running the script.

## Convert a zsh script

The tool identifies zsh by the opening shebang, not the filename. Use `#!/bin/zsh`, `#!/usr/bin/zsh`, or `#!/usr/bin/env zsh`.

```zsh
#!/bin/zsh
typeset label='two words'
print -r -- "${label}" > report
```

The single string declaration with `typeset` becomes `let label = 'two words'`. The `print -r -- ARG` form prints one argument followed by a newline using a fixed format string. Here it becomes `/usr/bin/printf '%s\n' $label > report`.

For zsh, supported commands are limited to `print -r -- ARG`, `printf`, `cat`, `grep`, `true`, `false`, `wc`, `sort`, `uniq`, `tr`, `head`, `tail`, `touch`, and commands specified by path. Use ordinary, mostly lowercase variable names. Check that the script doesn't depend on special variables, startup settings, or plugins.

The tool rejects `typeset` flags, multi-argument `print`, `=command` expansion, arrays, and option changes. It also rejects multiple redirections or redirection combined with a pipe (MULTIOS).

## Save output to a file in sh

This example writes to a file whose name contains a space, appends to it, then searches its contents. The last line prints `fallback` only if `cat` fails.

```sh
file='report file'
printf '%s\n' 'two words' > "$file"
printf '%s\n' 'tail' >> "$file"
cat < "$file" | grep tail && printf '%s\n' 'found'
cat missing 2> errors || printf '%s\n' 'fallback'
```

The tool converts `> "$file"` to `> $file` and preserves redirection order.

| Syntax | Requirements and conversion rules |
|---|---|
| `\|` | Put a command on each side. |
| `&&`, `\|\|` | Surround the operator with spaces. The tool checks every command, even those skipped by short-circuit evaluation at runtime. |
| `<`, `>`, `>>`, `2>`, `2>>` | Place the operator after the command name and separate it with spaces. Filenames follow the same conversion rules as ordinary arguments. |
| `2>&1` | Write this as a standalone operator separated by whitespace. |

The tool doesn't support `>out`, `<<`, `2>&2`, or redirections without a command. For errors reported by the shell itself, such as permission denied on an output file or a missing command, messages and exit codes may differ after migration.

## If conversion stops

In either mode, the tool reports the first unsupported line number and reason on standard error and exits with code 2. It doesn't emit a partial diff or script, or automatically run the input in another shell.

For example, if line 3 of `hello.sh` reads `echo $name`, the number of arguments in sh can depend on the value. The tool reports that an unquoted expansion can trigger word splitting and filename expansion:

```text
rush-migrate: hello.sh:3: 引用されていない展開は単語分割やファイル名展開を伴います
```

If you intended one argument, change the original sh script to use `"$name"`, verify its behavior, and convert it again. If you intended splitting, port that line by hand and specify the arguments explicitly.

Other unsupported constructs include `eval`, `source` and `.`, command substitution, wildcards, word concatenation, escapes, reassignment, redirections not listed above, and control structures such as `if`.

## Compare behavior before and after migration

Run `cargo test --test migration` to run the [comparison tests](../../tests/migration.rs). They run only predefined examples under `/bin/sh`, `/bin/zsh -f` when available, and rush, comparing argument boundaries, standard output, standard error, and exit status. The report example uses separate temporary directories to compare three output files, including NUL bytes and appended data, and to verify that a skipped command didn't create a file.
