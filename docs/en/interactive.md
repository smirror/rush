# Interactive use and inspecting results

[日本語](../interactive.md) · [Documentation](README.md)

Run `cargo run --bin rush` to start an interactive session. You can try the settings on this page for this session alone, without changing your usual settings or login shell.

## Find a command in history

1. Press Ctrl+R and start typing. rush searches in-memory history as you type.
2. Press Ctrl+R again for an older match, or Ctrl+G to cancel the search.
3. Press Ctrl+E to return to editing. Review the command before pressing Enter to run it.

History search works even if you have not enabled automatic suggestions with `suggest on`. `suggest off` hides suggestions but does not stop rush from saving history.

## Find names with Tab

By default, Tab finds names starting with the text you typed. If you remember only part of a name, **put `,` at the start of the last path component** and press Tab. Matches contain the characters you typed in order. For example, `cat src/,cmpl` matches `completion.rs`. This also works for commands and aliases.

Matching ignores ASCII case. It favors literal prefix matches, then matches that finish earlier in the name, then shorter names. Press Tab to cycle through multiple matches. Only candidates found within the [search limits](daily.md) are available.

### Complete filenames containing special characters

- rush escapes spaces, operators, parentheses, and similar characters. If you complete `victim).text()` after `let x = (echo data >,vtxt`, the `)` in the filename does not close the expression. Type the closing `)` separately.
- For filenames starting with `-` or named exactly `2`, rush adds `./` to avoid interpreting the name as an option or as part of `2>`. For example, completing a file named `--clipboard` from `image test ,clp` inserts `./--clipboard` rather than selecting an operation.

## Enter several lines at once

Press Ctrl+J to insert a newline in the editing buffer. For example, type `echo one`, press Ctrl+J, type `echo two`, and press Enter to submit both lines. Ctrl+C discards the entire buffer.

If your terminal marks the start and end of a paste (bracketed paste), even a trailing newline stays in the editor. Review the text, then press Enter to run it or Ctrl+C to discard it. Without those markers, each Enter submits a line, even when several lines arrive at once.

Write a statement on each line, as in a script. You cannot insert arbitrary line breaks inside an unfinished quoted string or pipeline.

[Live previews and Tab completion](live.md) apply to the line containing the cursor. If you type `echo one`, press Ctrl+J, and use Tab on `cat ,wsm` on the next line, the first line stays unchanged. Completion is unavailable inside quotes, in comments, or on suffixes such as `.text()` after a closed command expression.

## Customize the editing display and prompt

### Highlight syntax

`highlight on` colors commands, quoted text, and operators. The default is `highlight off`. Highlighting stays disabled when `NO_COLOR` is set, `TERM=dumb`, or `RUSH_NO_PREVIEW=1`.

### Show the Git branch

In a trusted working tree, use `gitprompt on` to add `[branch]` to the prompt. If there are changes, it shows `[branch*]` instead. The rest of the prompt follows your `prompt` setting. The default is `gitprompt off`.

rush queries `/usr/bin/git` before accepting input. Changes made while you type appear after the next command runs. Even for long listings, rush reads the entire output but keeps only the first 4 KiB to determine status. It ignores user Git configuration and submodules.

The branch is omitted outside a repository or when external filters are configured. It is also omitted if the query fails, the status is uncertain, or a process times out. The configuration check and status query each have a 400 ms timeout.

## Return to a directory

`dirs` lists up to 64 recent destinations, newest first. Use `jump 1` to return to the previous directory or `jump src` to visit the most recent directory whose path contains `src`. A failed move leaves directory history unchanged.

## Reload settings

In interactive mode only, `reload` rereads `~/.rushrc` and **replaces all current settings, including those entered at the prompt**. To remove an alias or undo an environment override, delete the corresponding line from the file and run `reload`.

Unlike startup, reload applies no changes if even one line is invalid. A missing file also leaves current settings intact. History, jobs, and pinned results are unaffected.

## Check warnings before running a command

rush warns about input such as `rm -rf target`, `chmod -R 777 target`, `git reset --hard`, `find . -delete`, `sed -i`, and `>`. **To try the preview only, clear the line with Ctrl+U instead of pressing Enter.** Warnings do not prevent execution.

For `/bin/rm` and `./rm`, the preview uses the final name in the path without checking what the path actually points to. It also expands aliases in the command being run and shows warnings and type hints in these contexts:

- The command inside `pin NAME COMMAND`
- Assignments using `let x = COMMAND`, `let job = spawn COMMAND`, or `(COMMAND).text()`
- Command conditions in `if` and parenthesized command expressions in `for`

`jq . | jq .` shows JSON, while `gzip -c file | jq .` shows a type warning. rush estimates types from options and avoids guessing when input is unknown or a stage has redirection. It neither reads nor converts the actual data.

## What happens to jobs when the shell exits

`&` lets you enter another command. It does not detach the job from rush. On a normal interactive exit (`exit` or Ctrl+D on an empty line), rush sends SIGHUP to unfinished jobs and SIGCONT to stopped jobs. A program that ignores SIGHUP may continue if its input and output allow it.

```text
nohup task > task.log 2>&1 &
```

Ignoring SIGHUP does not guarantee survival after either normal exit or disconnection. If rush dies without cleanup, for example from a terminal hangup or SIGKILL, the guard's pipe closes without a normal release. The guard sends SIGKILL to its own process group. `nohup` ignores SIGHUP, not SIGKILL. For work that must outlive the session, start it under a service manager instead.

Jobs captured with `let job = spawn …` and `stream` producers are managed together with their pipes, not detached. To collect status or output, use `wait` for `&` or `await` for `spawn` before exiting. These guarantees do not extend to descendants that move to a different process group.

## Inspect command results

### Review pipelines and their inputs and outputs

```text
ls | wc -l
flow
false
timeline
flow 1
```

`timeline` lists up to 64 pipelines in start order. Each entry shows a number, success or failure, exit code, elapsed milliseconds, and command names.

For background jobs, `未回収` means the exit result has not yet been collected. The job is not necessarily still running. Once collected, the elapsed time includes the time until `wait`.

Use `flow` for the most recent record or `flow NUMBER` for a particular record. Both show inputs and outputs for up to 32 stages.

- `2→pipe` means standard error was connected to the pipe.
- When pinning a result, capturing output in an expression, or running in the background, the first input is normally `null`. An explicit `<` appears as `<file`.
- Aliases inside `pin` appear under the expanded command name. Data types are estimates.

When `timeline` or `flow` displays successfully, it preserves the previous exit code. These records do not store arguments, filenames, or output contents. Ordinary input history may still retain what you typed.

### View pinned CSV or JSON as a table

```text
pin rows printf 'name,count\ncat,2\ndog,3\n'
table rows csv
pin objects echo '[{"name":"猫","count":2}]'
table objects json
```

- CSV uses the first row as the header. Quoted fields can contain commas, newlines, and double quotes.
- For a JSON array of objects, each key gets a column. Scalars and mixed arrays appear in a single `value` column.

Input must be UTF-8 and at most 256 KiB. The display is limited to 20 rows and 8 columns and switches to a vertical layout on narrow terminals. Use a reference such as `@file:rows` to reuse the original bytes.

## Save pinned results and restore them in another session

```text
session save 'review.pins'
```

1. Run the command above in a trusted directory. It saves only the names and original bytes of all pinned results to a new file. It will not overwrite an existing file.
2. In another session, run `session restore 'review.pins'`, then check the results with `pins`. Jobs, commands, directory history, and environment variables are not restored.

There is no automatic save or load. Type the command, operation name, and path directly, without aliases or expansion. The limit is 16 results of up to 4 MiB each.

rush refuses to restore from links or files readable by other users. If the data is corrupt, exceeds a limit, or contains a name conflict, nothing is imported. The CRC detects corruption. It does not encrypt the data or prevent tampering.

## Zoom and compare images

```text
image before old.png
image after new.png
view before 50
view after 125
view --side before after
```

`view NAME PERCENT` sets the scale to 25–200% of the normal display area. The actual size depends on terminal width and rounding to whole cells.

`view --side` creates a comparison PNG with each image fitted into a 240×120 pixel area, one on each side. It leaves the originals untouched.

Each PNG is limited to 256 KiB and 4,096 pixels in each dimension. Comparison also limits decoded data to 16 MiB per image. A text view is available if the terminal lacks image support or is fewer than 36 columns wide for comparison. See [Supported terminals and input methods](workspace.md).
