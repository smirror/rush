# rush roadmap

[日本語](../roadmap.md) · [Documentation](README.md) · [Design](design.md)

rush aims to let you automate work without rewriting the commands you tried at the prompt. The first priorities are to **run commands in the intended directory** and **catch mistakes before you press Enter**.

## Available today

- [Everyday use](daily.md): configure aliases and environment variables, use [previews and completion](live.md), inspect pipeline stages with `flow`, and compare [saved results](workspace.md).
- [From the prompt to a script](automation.md) ([issue #18](https://github.com/smirror/rush/issues/18)): receive arguments through `argv`, reuse captured output, and check syntax with `--check` without running commands.
- [Functions and pipelines](composition.md) ([issue #19](https://github.com/smirror/rush/issues/19)): place functions in a pipeline, pass an array as separate arguments, send bytes to standard input, and process large outputs incrementally.

## Behaviors to fix first

The following observations are from `a1f475f`. **The changes described below are proposals, not features you can use yet.**

### 1. Reject extra arguments rather than silently ignoring them

Given two directories named `a` and `b`, `try: cd a b` ignores `b` and changes into `a`. Because the command succeeds, a subsequent `printf reached > output` writes to `a/output`. Passing two arguments to `cd ...$argv` has the same effect.

The proposed rule is to accept zero or one argument to `cd`. Extra arguments should leave the directory unchanged, and `try:` should stop subsequent writes. A quoted path such as `'two words'` must still count as one argument. `exit 7 8` and `jobs extra` also ignore extra arguments. The preview and runtime should enforce the same rules for each built-in.

### 2. Keep the working directory consistent across processes

Even if `PWD` points to the correct directory at startup, after `cd a` the output of `/bin/pwd` differs from both `echo $env.PWD` and `printenv PWD`. The latter two still show the original directory. `jump` can produce the same discrepancy.

After a successful change, update `PWD` for both rush and its child processes, and save the previous directory in `OLDPWD`. A failed change should leave both the directory and the visit history intact. We still need to decide how to handle symbolic links and explicit user overrides.

### 3. Distinguish help requests from script paths

Today, `rush --help` and `rush --version` treat the argument as a file name. If the file doesn't exist, the command fails. If it exists, rush runs it.

Recognize these flags in the first argument position and display usage or version information without executing a file. Explicit paths such as `rush ./--help` should still work. In `rush task.rush --help`, the flag should remain an argument to the script.

## Features to consider next

| Feature | Current behavior and proposed change |
|---|---|
| Private input | `suggest off` hides suggestions but still saves history. Cancelling a block with Ctrl+C can leave earlier lines accepted with Enter in history. Offer a mode that omits commands from both search and the history file, and discard cancelled blocks as a unit. |
| Function and variable completion | Tab can complete `$r.dur` to `$r.duration`, but it doesn't offer the same help for user-defined functions or ordinary variable names. Offer in-scope names on explicit Tab without exposing values or function bodies. |
| Configuration checks | `suggest maybe` passes a script syntax check but fails on `reload`. Provide a check that applies the rules of `.rushrc` and reports the line and reason without changing the session. |
| Array and JSON access | You can iterate over arrays with `for`, but not select an element by index or read the number of arguments in `argv`. A literal JSON key `team.name` also needs a way to distinguish it from nested fields. Report missing keys, out-of-range indexes and type errors separately. |

## Performance and compatibility

The macOS startup target is a median of at most 4 ms for each of three sets of 61 trials and for all 183 trials combined, using the [same measurement procedure](distribution.md#measuring-startup). Startup improvements should not slow down the first keystroke, editing long lines or Tab completion.

Ordinary pipelines must continue to stream bytes unchanged. Completion must not run the command being edited, and rush must not pass unrecognized input to another shell.
