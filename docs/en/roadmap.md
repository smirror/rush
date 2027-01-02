# rush roadmap

[日本語](../roadmap.md) · [Documentation](README.md) · [Design](design.md)

rush aims to let you safely automate work without rewriting the commands you tried at the prompt. The first priorities are to **keep the target consistent however you enter a command** and **make the target and previous failures clear before you run it**.

## Available today

- [Everyday use](daily.md): configure aliases and environment variables, use [previews and completion](live.md), inspect pipeline stages with `flow`, and compare [saved results](workspace.md). Press Tab to complete session function and variable names. Start without input history using `rush --no-history`.
- [From the prompt to a script](automation.md) ([issue #18](https://github.com/smirror/rush/issues/18)): receive arguments through `argv`, reuse captured output, and check syntax with `--check` without running commands.
- [Functions and pipelines](composition.md) ([issue #19](https://github.com/smirror/rush/issues/19)): place functions in a pipeline, pass an array as separate arguments, send bytes to standard input, and process large outputs incrementally.

### Safeguards against unintended execution and writes

| Operation | Current behavior |
|---|---|
| `cd` and `jump` | `cd` accepts zero or one argument after expansion. `try: cd a b` leaves the directory unchanged and stops subsequent writes. `cd 'two words'` passes one argument. After a successful change, both commands [update `PWD` and `OLDPWD` using physical paths](daily.md#change-directories). |
| Startup options | With the option as the first argument, `rush --help` shows usage information and `rush --version` shows the version. Neither runs a file with the same name. An explicit path such as `rush ./--help` runs the file. `rush task.rush --help` passes `--help` to the script. |
| [Arguments and redirection](language.md) | `$env.NAME` reads the session value in assignments, comparisons, functions and external commands. JSON `null` does not implicitly become an argument, either alone or in an expanded array. `1>` redirects standard output. Unsupported forms such as `3>` and `&>` fail before any file is changed. `exit` accepts status codes from 0 to 255. |
| [Jobs and interrupts](interactive.md) | Ctrl+C or Ctrl+\ interrupts an interactive `wait` without losing the job. `&` does not detach a job. Even `nohup` does not guarantee that a job will outlive the shell. |

## Priorities

### 1. Keep the intended target from input to execution

- **Home directory completion** ([issue #40](https://github.com/smirror/rush/issues/40)): an unquoted `~` or `~/…` written directly as an ordinary argument uses `HOME` at execution time. But if both the home directory and `./~/` contain a file named `same`, pressing Tab after `cat ~/sa` selects `./~/same`. For now, type the full home path without pressing Tab. The proposed fix is to complete an explicit `~/` from home and an explicit `./~/` from the working directory.
- **Reloading settings**: a successful `reload` resets overrides for `PWD` and `OLDPWD` without changing directories. A child process may receive a value that differs from its actual location. Whether to preserve the values set by directory changes and how to handle explicit settings in `.rushrc` remain open questions.
- **Built-in arguments**: `exit 7 8` uses only the first value, and `jobs extra` ignores the extra argument. One proposal is to reject these forms and apply the same rules in the preview and at execution time.

### 2. See the target and the previous result before pressing Enter

Phase A of [issue #45](https://github.com/smirror/rush/issues/45) is partially implemented. `prompt starship` puts the location and input on separate lines. It shows success or failure, elapsed time for commands taking at least two seconds, and the number of unfinished jobs. Use `prompt reset` to restore the default. **This display does not tell you whether you are targeting production.**

- **Remaining in phase A**: indicate a non-writable directory, SSH host, user, container, exit code and signal name, and distinguish stopped jobs. The Kubernetes context and namespace need to reflect command-line overrides and configuration changes. How to read the configuration and how users register production targets are still open questions.
- **Later proposals**: phase B covers cloud, Docker and Terraform targets; C covers terminal integration and completion notifications; D covers Git details, tool versions and virtual environments. The two-line prompt already includes some of D: Git information with `gitprompt on`, plus package and Rust versions when they can be determined.

## Ideas for simpler automation

- **Configuration checks**: `suggest maybe` passes a script syntax check with `--check` but fails on `reload`. A dedicated check could apply the rules of `.rushrc` and report the line and reason without changing the session.
- **Array and JSON access**: you can iterate over arrays with `for`, but not select an element by index or read the number of arguments in `argv`. We also need a way to distinguish a literal JSON key `team.name` from the field `name` nested under `team`. Diagnostics should distinguish out-of-range indexes, missing keys and type errors.

## Performance and compatibility

The macOS startup target for the default prompt is a median of at most 4 ms for each of three sets of 61 trials and for all 183 trials combined, using the [same measurement procedure](distribution.md#measuring-startup). The release build in [PR #53](https://github.com/smirror/rush/pull/53) with previews enabled measured 3.788 / 3.734 / 3.684 ms per set and 3.724 ms overall. These historical results are not guarantees for the current build or the two-line prompt. Comparisons should also cover the first keystroke, editing long lines and Tab completion.

Ordinary pipelines must continue to stream bytes unchanged. Completion must not run the command being edited, and rush must not pass unrecognized input to another shell.
