# Design principles behind rush

[日本語](../design.md) · [Documentation](README.md)

rush aims to be **fast to use and easy to write**. We measure speed by startup time, input responsiveness, and execution overhead. The test of usability is how little you need to change a command you tried at the prompt to automate it.

This page explains the design choices behind those goals. See the [scripting language](language.md) for syntax and limits, and the [roadmap](roadmap.md) for feature plans.

## Working with existing shells

rush uses Unix processes, arguments, standard streams, exit statuses, and signals. Command invocation, pipes, redirection, `&&`, `||`, and `&` use familiar syntax. The goal is not to reproduce every POSIX grammar rule or implicit expansion.

| Goal | Approach |
|---|---|
| Run an existing script | Name its interpreter, as in `sh script.sh` or `bash script.sh`. Executable files can also use a shebang. |
| Automate a new task | Write in the same rush language you use at the prompt. |
| Port existing work to rush | Use the separate [rush-migrate](migration.md) tool to convert only the syntax it supports. |

Running an existing script and porting it to rush are separate tasks. **There is no POSIX mode.** If rush finds a syntax error, it never retries the input in another shell.

## Commands as expressions

Start with a command and add variables, branches, and loops as needed. For example, you can put `git ls-files | sort` on the right side of an assignment exactly as you tried it at the prompt.

```text
let result = git ls-files | sort
if result.status == 0 {
    for file in result.lines() {
        echo $file
    }
}
```

- **Ordinary execution** streams output to the terminal or the next process. rush does not buffer the entire output of a command whose result you never inspect.
- **Expressions that capture results** give you separate access to standard output, standard error, exit status, and elapsed time.
- **Asynchronous execution** lets you wait for or interrupt a running process later. Use `spawn` / `await` / `cancel` for captured results and `&` / `jobs` / `fg` / `bg` / `wait` for terminal job control.

Leave work beyond small automation tasks to external programs. Rather than embedding a particular general-purpose language, rush calls tools such as nue directly, as in `nue transform.nue`.

## Preserve bytes and convert only when needed

By default, `|` carries a Unix byte stream. In `tar cf - src | gzip > src.tar.gz`, for example, converting to UTF-8 or stripping newlines along the way could corrupt the archive.

```text
let branch = (git branch --show-current).text().trim()
let package = (cat package.json).json()
let raw = (cat image.png).bytes()
```

When you need a value, choose a conversion such as `.text()`, `.lines()`, or `.json()`. **Command failure and conversion failure are separate.** Even if a command exits with code 0, `.json()` reports a conversion error if the output is invalid JSON.

The combination of commands and expressions draws on [Nushell](https://www.nushell.sh/book/pipelines.html). The result APIs draw on [zx](https://github.com/google/zx) and [Bun Shell](https://bun.sh/docs/runtime/shell).

## Explain while editing, execute after submission

As you type, rush parses the input, checks types, and explains the command. **It never runs the external command you are typing to see what it does.** For example, [built-in definitions](live.md) let rush suggest modes and paths for `chmod`. If an external command’s output format is unknown, rush leaves it unknown. A filename extension alone never triggers conversion or execution.

| Consideration | How it guides input assistance |
|---|---|
| Type | Suggest arguments, show value constraints, and estimate the types flowing through a pipeline where known. |
| Effect | Identify reads, writes, deletions, network activity, interactive input, and other effects. |
| Cost | Bound processing time, input bytes per line, token count, and displayed characters. |

The preview explains each pipeline stage and redirection using the input text, aliases, and built-in definitions. It does not evaluate expressions or variables inside arguments.

| Input | Before submission |
|---|---|
| `chmod -R 755 src` | Explain the mode and target without changing permissions. |
| `rm -rf target/` | Explain the target and recursion without scanning the tree or estimating entry counts. |
| `curl …`, `read`, or an unknown command | Explain only what is known. Do not start network activity or wait for input. |
| `cat data > out` | Show the redirection target without creating or truncating `out`. |

A preview is not a guarantee of what will happen. Execution uses the state at the time you submit the line.

### Keeping line editing responsive

- [Input assistance](../../src/live.rs) uses only local input and in-memory information for warnings and highlighting. Optional history suggestions also search in memory. Pin names, record numbers, variable names, and types for completion are ready before line editing begins.
- The optional [Kubernetes hint](live.md) is an exception to in-memory analysis. The [reader](../../src/kube/config.rs) checks file metadata on demand, including inode changes after atomic replacement. Only paths identified as local after checking mounts and symlinks qualify. On a cache miss it reads regular files (up to 16 paths, 1 MiB total), rechecks metadata and publishes the merged context data together. Missing files in a list are skipped; a missing explicit `--kubeconfig` file fails the lookup. The cache retains context names and namespaces, not tokens or certificates. Neither CLI tools nor credential plugins run, and rush makes no cluster request.
- The [prompt and hint](../../src/kube.rs) share one reader but use separate replies. The header allows 100 ms for lookup; the hint uses what remains of its 5 ms budget. A failed or late lookup never substitutes an older result. These are wait limits, not guarantees that filesystem calls finish in time.
- Only an explicit Tab requests a search for completion names on disk. For both ordinary and subsequence matching, [completion](../../src/completion.rs) checks mount types and link targets and limits the search. It skips individual metadata lookups only when directory entries supply type information. Editing the input invalidates stale suggestions.
- rush fetches [Git information](../../src/navigation.rs) only when explicitly enabled and only before editing begins. Ctrl+J does not submit the line. Redrawing after Ctrl+C reuses the existing label. `reload` uses the same declarative syntax as startup and replaces the configuration only if every line succeeds.

## Reuse interactive results in automation

The [automation examples](automation.md) show how to work with data you already have instead of repeating the operation that produced it. `argv` arrives as an array before evaluation starts. `pin-from` saves an existing byte sequence. `--check` uses the evaluator’s grammar for statements, expressions, and pipelines but has no execution `Host`.

The [timeline](../../src/timeline.rs) records each stage’s command name, redirection order, inferred types, and exit state without tapping into ordinary streams. Until a child has been reaped, a successful launch does not count as successful completion. Unlike the history file, the timeline is not appended to disk.

The runtime allocates a slot for each PID in launch order and records its termination reason exactly once. `flow` can inspect the first 32 stages without retaining arguments or the job itself.

### Separate stored data from its presentation

The [workspace](workspace.md) uses the original bytes for comparison and reuse even when previews are truncated. Side-by-side views stack vertically on narrow terminals. Creating [tables](../../src/workspace/table.rs) or [PNGs for image comparisons](../../src/workspace/view.rs) leaves the original data intact.

PNG input can come from a path, Base64, or the macOS pasteboard. rush loads [AppKit](../../src/workspace/clipboard/appkit.rs) only on the first explicit request to read the pasteboard. It does not handle audio or video. [Snapshots](../../src/workspace/session.rs) contain only names and bytes. rush validates all incoming pins before merging them with the current set.

## Compose functions and streams

In the [composition examples](composition.md), ordinary execution and capture follow the same rules for binding function arguments. Arrays expand only at explicitly marked argument positions. Concatenation produces a value. Only an explicit `try:` propagates the default success or failure decision to the evaluation as a whole.

- The `<<<` writer runs independently of child startup. If the pipe fills up, the writer waits for space.
- `stream` processes one item before reading the next. Unlike ordinary capture, it runs the producer in a separate process group and reaps it when iteration ends or is interrupted. One internal process keeps the group alive so rush can still interrupt it if descendants inherit the pipe.

## Responsibilities by layer

| Layer | Responsibilities |
|---|---|
| Terminal UI | Edit input, render completions, diagnostics, and previews, and provide fallbacks for unsupported terminal features. |
| Shell Core | Parse incomplete input, evaluate expressions, manage session state and command definitions, and plan and explain execution. |
| Runtime | Handle process creation, pipes, file descriptors, signals, waiting, and interruption. |
| External tools | Manage environments, packages, and tasks, and help migrate existing scripts. |

## From input to result

1. **Input and evaluation.** [shell.rs](../../src/shell.rs) manages the terminal and history. [live.rs](../../src/live.rs) explains the line as you type. After submission, interactive commands and scripts share the evaluator in [language.rs](../../src/language.rs).
2. **Parsing and expansion.** [parser.rs](../../src/parser.rs) validates quoting and operators across the entire line. After resolving `&&` / `||`, rush expands `$name`, `$env.NAME`, `@name`, and unquoted filename patterns only in pipelines that will run. An alias expands once to a fixed sequence of leading arguments. Values are never reparsed as syntax, and even an empty string counts as one argument. [Configured](daily.md) environment variables apply at child startup without changing the parent’s environment.
3. **Launch and redirection.** [runtime.rs](../../src/runtime.rs) connects stages with OS pipes. A dedicated child entry point applies redirections after the first `exec`, then runs the target program under the same PID. Opening a FIFO in the parent or inside `pre_exec` could prevent the parent’s `spawn` from returning until the other end opens.
4. **Output and exit status.** Only capture reads standard output and standard error separately and concurrently, up to 8 MiB each. A wait thread per job reaps the children. The last stage supplies the exit code regardless of completion order. Code 0 is true, independently of whether output conversion succeeds.

## Jobs and terminal ownership

### Interactive handoff and interruption

The interactive shell creates a process group for each pipeline. It hands the terminal to a foreground job before the job starts reading only if it can confirm that rush itself is in the foreground both at startup and just before handoff.

On macOS, a single command without environment overrides or redirections [starts suspended](../../src/runtime/darwin.rs) and resumes after handoff. Otherwise, the first child takes the terminal before `exec`. rush also checks ownership for `fg` and when waiting for asynchronously captured results. For foreground pipelines with `<<<` input or functions, and for synchronous captures (`let`, `pin`), rush waits for an internal process to finish starting, then hands the terminal to its group before any stage starts. The process does not own the terminal during that wait, so Ctrl+Z or Ctrl+C cannot stop it and leave startup hanging. rush reclaims the terminal after collecting a capture or if startup fails. `spawn` starts in the background and receives the terminal when its result is awaited. rush does not send SIGCONT then, so a stopped job is aborted instead of resumed.

Captured pipelines in their own group, synchronous or asynchronous, cannot be resumed with `fg`. If even one stage is stopped while rush waits for the result, it kills and reaps the whole group, reclaims the terminal, and reports an error. After a terminal Ctrl+C interrupts a capture, rush waits only briefly for EOF, even if a process that left the group with `setsid` still holds a pipe. Cancellation and shell exit read a bounded amount of already buffered output without waiting for EOF. rush never signals processes outside the group.

During an interactive `wait`, the shell keeps the terminal. Ctrl+C interrupts the current evaluation (exit code 130), while Ctrl+\ interrupts only the wait (131). Jobs remain in both cases, and the shell does not exit. Only a Ctrl+\ received after the wait begins counts. The wait accepts it even if the shell inherited an ignored SIGQUIT, while external commands still inherit that setting. The shell ignores SIGTTOU to reclaim its terminal, but children restore the default action before executing an external command, without disrupting the terminal handoff.

rush distinguishes SIGINT reported by `waitpid` from the last pipeline stage’s exit code. A foreground interrupt propagates through the current evaluation, unwinding functions and loops. The interrupt state clears at the next prompt.

### Stopping and resuming scripts

In a script, synchronous pipelines, `let` captures, and `pin` stay in the caller’s process group. The outer shell stops and resumes the whole group. A stop notification does not count as completion: the script waits for the children to exit.

On SIGINT, the script reaps its children and exits with code 130 without running subsequent statements. It stops writing unread `<<<` input, so a grandchild that keeps standard input open after the direct child exits cannot keep the script waiting. If a grandchild still holds a standard output or standard error capture pipe after the direct child exits, the script stops reading. Partial output does not become a result, and the script sends that grandchild no additional signal. Even if startup fails partway through, rush does not signal the entire shared group.

Explicit `&` and `spawn` operations use separate groups even in scripts. They do not stop with synchronous work.
