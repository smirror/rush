# Everyday settings and commands

[日本語](../daily.md) · [Documentation](README.md)

## Save startup settings

Put settings you use regularly in `~/.rushrc`. rush reads it at startup only in interactive mode. To try these settings first, enter them one line at a time at the prompt. Settings entered this way last only for the current session. rush does not inherit zsh functions or aliases.

```text
alias la='ls -la'
alias ll ls -l
export EDITOR=vi
export PROJECT 'my project'
path prepend '/opt/homebrew/bin'
```

### Define an alias

With these settings, `la src | cat` runs as `ls -la src | cat`. Use `unalias la` to remove the alias.

Alias names can contain letters, digits, and `_`, but cannot start with a digit. rush replaces only the command name and expands aliases just once. Specify a command and fixed arguments, not pipes or redirections.

### Set environment variables and PATH

- Use `export NAME=VALUE` or `export NAME VALUE` to pass a value to future child processes. Remove it with `unset NAME`.
- To read an environment variable, pass it as a single unquoted argument, as in `echo $env.PROJECT`. `$name` still refers to a rush variable.
- `export PATH=/bin:/usr/bin` replaces the entire PATH. To add one directory to the existing PATH, use `path prepend DIR` at the front or `path append DIR` at the end. rush does not automatically expand `~` or `:$PATH`.

### Prepare the settings file

Use a regular UTF-8 file you control, no larger than 64 KiB. Symlinks are not allowed. Use only trusted values for PATH and aliases because they can change which programs run.

`~/.rushrc` is not a script. It accepts only blank lines, comments starting with `#`, and configuration built-ins. Values are literal. At startup, rush reports the line number of each invalid entry and skips that line. See [Interactive use](interactive.md) for how to reload settings later.

## Configure history suggestions and the prompt

```text
suggest on
prompt 'OK> ' 'ERR> '
```

You can put both settings in `~/.rushrc`.

### Start without input history

Run `rush --no-history` to start an interactive session that neither reads nor writes `~/.rush_history` and keeps no in-memory input history. Up Arrow and Ctrl+R cannot recall commands, and even `suggest on` shows no history suggestions. Rush still loads `~/.rushrc` and supports live previews.

Even in ordinary sessions, Ctrl+C while editing discards the entire unfinished block, including lines already accepted with Enter. Only when the block closes does each Enter submission enter history. Lines joined with Ctrl+J stay in one entry. Ctrl+C after execution starts does not remove that entry.

**This covers input history only.** `timeline` and `flow` still show execution details such as command names and exit status. Terminal scrollback and logs kept by other programs may retain input or output.

The option takes no further arguments. Use `rush ./--no-history` to run a file with that name. In `rush task.rush --no-history`, the script receives the flag as an ordinary argument.

### Finish a line from history

Suggestions are off by default. Use `suggest on` only if it is safe to display past commands on your terminal.

When the cursor is at the end of the line and you have typed at least 2 bytes, rush searches the last 100 history entries for a matching prefix. It displays the remaining text with `[履歴 →]` if that text is at most 120 bytes and contains no control characters.

- Press Right Arrow to insert the suggestion. Nothing runs until you press Enter.
- Press Ctrl+U to clear the suggestion and your input.
- **`suggest off` hides suggestions. It does not stop rush from saving history.**
- `RUSH_NO_PREVIEW=1` disables both history suggestions and [live previews](live.md).

### Change the prompt after success or failure

The first argument to `prompt` is the text to show after success, and the second is the text to show after failure. Each is limited to 120 bytes and cannot contain control characters. Use `prompt reset` to restore the defaults.

### Put the working directory above the input line

The default prompt is unchanged. Run `prompt starship` interactively or put it in `~/.rushrc` and run `reload`. This built-in style needs neither fish nor Starship and ignores Starship configuration. It changes only the normal interactive prompt, not `... `, scripts or `--check`.

```text
demo on  main [!?] is 📦 v0.2.0 via 🦀 v1.101.0 took 3s
✦2 stopped:1 ❯
```

- The first line shows a shortened directory, with `🔒` if the write check reports permission denied or a read-only filesystem. SSH environment variables trigger a host name and, when known, a user name. The user also appears for effective root or when `USER` differs from `LOGNAME`. Container environment variables or marker files can add `[container]`.
- `❯` is green on success and red on failure. Look above it for the status (`✘ 1`). Launch failures can add `126 cannot execute` or `127 command not found`; a reported signal can give `✘ 137 SIGKILL`. A numeric exit alone does not imply a cause. For pipelines, check the final stage, not every stage. `took` appears from two seconds onward.
- `✦` means one unfinished job; `✦2 stopped:1` means two, one stopped. No jobs means no count. `NO_COLOR` keeps `PROD` and marks failure with `!` on the input line. Dumb terminals or non-UTF-8 locales use alternatives such as `[locked]`, `jobs:2` and `>`.
- Enable `gitprompt on` for branch and status (`!` changed, `?` untracked).

The prompt never runs project commands or `rustc`. It displays a literal package version from the current directory's `Cargo.toml` and an installed rustup toolchain only when its selection can be verified. `gitprompt off` skips Git probes.

### Mark production Kubernetes contexts

```rush
prompt starship
kubeprod 'prod-*'
kubealias 'prod-west' 'west'
kubeshow auto
```

`kubeprod` matches the **original context name**; only `*` is a wildcard. Production is never inferred. `kubealias` changes only the displayed name of an exact match. With these settings, `prod-west` in namespace `payments` appears as `PROD west (payments)` (red when colored).

`kubeshow auto` (default) puts only registered production matches in the header. With no patterns it skips the header lookup. `kubeshow always` also shows other targets, e.g. `k8s dev (default)`. A failed lookup shows `接続先不明` (unknown target) if space permits. Narrow displays may shorten the path or omit details, even jobs or status; a resolved `PROD` label stays and may wrap. Slow or uncertain probes may leave fields out. Check the [live preview](live.md) for command-specific overrides.

`kubeprod --clear` removes all patterns; `kubealias --clear` removes all display names. `prompt reset` restores the default and `prompt 'OK> ' 'ERR> '` selects fixed text. Neither clears Git or Kubernetes settings. `reload` replaces session settings from defaults plus `~/.rushrc` only if the whole file is valid.

## Change directories

`cd` goes home. `cd DIR` accepts exactly one directory. Quote names with spaces, as in `cd "my project"`.

After a successful `cd` or `jump`, `$env.PWD` is the new directory and `$env.OLDPWD` is the directory you just left. Both are absolute paths with symbolic links resolved. Child processes see the same values, even if you previously used `export` or `unset` on either variable.

A failed move leaves the directory, visit history and both variables unchanged. If rush cannot read a path or represent it as UTF-8, the move still succeeds and rush unsets only the affected variable.

A successful `reload` resets these overrides like other settings; it does not move you.

## Complete names with Tab

Type an unquoted prefix such as `cd sr` or `cat src/ma`, then press Tab. Matches include executables on PATH, aliases, directories, and files. For `cd`, only directories qualify. rush escapes spaces, `|`, and similar characters when inserting names.

When you type `~/` directly in an ordinary argument, Tab searches the current session's `HOME` and keeps `~/` in the input. A relative `HOME` is resolved from the working directory. If `HOME` is unset, empty or cannot be searched, rush does not fall back to a local directory named `~`. Type `./~/` for that directory. In redirection targets, `~/` does not stand for home.

rush looks up names only when you press Tab. It never runs commands to test them as you type.

- Only mounts identified as local are searched. Changing the case of a nonlocal mount name does not make it eligible. rush also omits candidates if alternate Unicode spellings make the classification uncertain.
- rush checks the first 32 directories on PATH. Search limits are 4,096 entries per directory, 8,192 entries total, 100 candidates, and 8 levels of links.
- rush checks a 30 ms budget at each step and may stop early. It cannot limit the duration of an individual OS call.

## Match filenames with wildcards

When you submit a line such as `ls *.rs src/*.rs`, rush expands `*` and `?` in unquoted arguments to matching filenames. To include dotfiles, specify the leading `.` explicitly.

`.*` and `.?*` match real hidden files and directories. Wildcards never match `.` or `..`, so `.*/*` searches only inside hidden directories. You can still write `.` and `..` explicitly, as in `./.*` and `../*.rs`.

No matches, more than 4,096 matches, and recursive `**` are errors. rush does not expand `'*.rs'`, `\*.rs`, variable values, or redirection targets. It skips searches in conditional branches that do not run.

## Refer to your home directory with `~`

An unquoted `~` or `~/…` written directly as a command argument expands to `HOME` just before that command runs. `HOME` must point to an existing directory. A relative path is resolved against the working directory at expansion time. In `~/new.txt`, `new.txt` does not need to exist yet.

If `HOME` is unset, empty, missing on disk, or not a directory, rush reports an error and does not launch the command. Commands that do not run are not checked.

rush does not expand `'~'`, `\~`, values from variables or `argv`, or `~user`. These rules apply to command arguments. Setting values in `~/.rushrc` remain literal.

## Troubleshoot command failures

- Command not found (exit code 127): check the name and PATH. If `la` is undefined, rush also shows an example alias.
- Permission denied (exit code 126): check the file type and permissions.
