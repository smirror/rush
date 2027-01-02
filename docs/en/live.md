# Live previews and completion

[日本語](../live.md) · [Documentation](README.md)

As you type in an interactive terminal, rush shows `[未実行]` (not yet run) and an explanation to the right of the input line. The explanation is not part of your input. Right Arrow does not insert it.

**To try a preview without running the command, press Ctrl+U to clear the line instead of pressing Enter.** On Enter, rush parses and runs the input independently of the preview. To start with previews and completion disabled, use `RUSH_NO_PREVIEW=1 cargo run --bin rush`.

## Read a preview

| Input | What the preview means |
|---|---|
| `chmod -R 755 src` | Change permissions recursively. `rwxr-xr-x` gives the owner read, write, and execute permissions, and the group and others read and execute permissions. The preview supports three- and four-digit octal modes. |
| `rm -rf target/ 'a b'` | The options request recursive deletion without confirmation. The targets you entered are `target/` and `a b`. rush does not check whether they exist or count their contents. |
| `cat <data \| mystery >out 2>>log` | Shows the input source, a stage with unknown effects, the overwrite destination, and the destination for appending standard error, in order. `2>&1` sends standard error to standard output. |
| `curl x \| read` | Warns of possible network activity or a wait for standard input. The preview neither connects nor reads. |
| `cat >` | The operator at `5文字目` (character 5) lacks a redirection target. rush also flags unclosed quotes and trailing `\`, `\|`, `&&`, or `\|\|`. |

### Check whether `rm` requests confirmation

After expanding aliases, rush reads short options one character at a time from left to right. The last `-i` or `-f` wins. Even with `alias rm='rm -i'`, the preview changes as follows:

| Input | Preview |
|---|---|
| `rm -rf target` | 再帰削除（確認なし指定） — recursive deletion, no confirmation requested |
| `rm -rf -i target` | 再帰削除（確認指定） — recursive deletion, confirmation requested |

Everything after `--` is a target name. If an unknown option, `--help`, an unexpanded value, or similar input makes the outcome unclear, rush displays `作用・確認動作は不明` (effect and confirmation behavior unknown). It does not claim that anything will be deleted or identify definite targets. It still calls attention to a standalone `-r` or `-f`.

The preview interprets the options you entered. It cannot guarantee whether the external program will actually prompt you.

### Check aliases and built-in arguments

The preview describes `ls` as a listing, `ls -la` as a detailed listing including hidden files, and `grep -in` as a case-insensitive search with line numbers. The same [command definitions](../../src/live/definitions.rs) apply to [aliases](daily.md). After `alias la='ls -la'`, typing `la` shows the expansion and its explanation.

If rush can determine the arguments to a built-in or settings command after one round of alias expansion, it checks them just as it would at execution time. For example, `exit invalid`, `reload extra`, and `suggest invalid` show `実行不可` (cannot run). These argument checks neither apply settings nor read files. It cannot predict outcomes that depend on runtime state, such as whether a job is still alive or a file exists.

Call functions directly by name. If a function named `pin` exists and you define `alias p pin`, `p result printf ok > out` does not pin a result. rush rejects it as a function call through an alias. When a rejected stage prevents the entire pipeline from starting, the preview does not say that earlier or later stages will overwrite files or pin results either.

### Check the data type between pipeline stages

`ls | grep foo` shows `[テキスト]` (text), while `gzip -c file | grep foo` shows `[型注意: gzip → テキスト]` (type warning: gzip to text).

These hints reflect typical command combinations. rush does not inspect the data or verify the identity of the executables. It avoids assumptions about unknown types, such as the output of `cat`, and omits warnings for stages with redirection. Type warnings neither block execution nor convert data.

## Check the Kubernetes target before Enter

With [the built-in `prompt starship` style](daily.md), typing `kubectl`, `helm` or `k9s` can add `[未実行] k8s dev (default)` even in `kubeshow auto`. This single-line hint needs the interactive preview helper. It is absent with `RUSH_NO_PREVIEW` set at startup, `TERM=dumb`, continuation or multiline input, or a default or fixed prompt. `NO_COLOR` alone does not disable it.

- For `pin pods kubectl --context prod-west get pods` and `let pods = kubectl --context prod-west get pods`, the hint shows the target of the command whose result you save. In `kubectl --context prod-west exec -it pod -- sh`, arguments after `--` do not select a cluster. `helm --kube-context prod-west list -A` covers all namespaces.
- `kubectl --context prod-west -n billing get pods` can show `PROD west (billing)` with the guide’s settings, even when the current context is `dev`. Adding `-ojson` does not change the target. `kubectl --context prod-west get pods -A` covers all namespaces, so the hint reads `PROD west (all namespaces)`. A command alias such as `alias k='kubectl --context prod-west'` works too. Use `--namespace` or `-n`; for Helm use `--kube-context` rather than `--context`. Helm flags take precedence over session `HELM_KUBECONTEXT` and `HELM_NAMESPACE`.
- To set the environment for one invocation, use `env KUBECONFIG=other kubectl get pods`. The preview also recognizes `KUBECONFIG=other kubectl get pods`, **but the bare assignment prefix is not new rush execution syntax**. `kubectl --kubeconfig other get pods` selects just that file instead of the environment’s list.
- Otherwise rush reads `$KUBECONFIG` (colon-separated), or `~/.kube/config` if unset or empty. The first nonempty `current-context` and first whole entry for each context win. A missing or empty namespace means `default`. An override still needs a defined context.

A relevant edit rechecks file metadata, so the hint can reflect an atomic file replacement while the printed header still shows the old context. A failed lookup, timeout or ambiguous input such as `kubectl --context` can show `接続先不明` (unknown target), not the last known target. Unrecognized forms may get no hint. This is not a full CLI parser or an execution guard.

## Complete input with Tab

Press Tab to complete the word immediately before the cursor. Suggestions depend on its position:

- `ch` → `chmod`
- `chmod -R 75` → complete the mode to `755`.
- `.` where a path is expected → `./`
- `rm -` → choose from options such as `-i` and `--`.

If you define a function `demo_run` and a variable `demo_arg` in the current session, press Tab after `demo_r` in command position or `echo $demo_a` in an argument to complete `demo_run` or `echo $demo_arg`. Tab offers names only, never function bodies or variable values. Quoted `'$demo_a'` stays literal.

Only an explicit Tab press adds actual command names and paths from a [limited local search](daily.md). See [Interactive use](interactive.md) for fuzzy matching and multiline editing.

## Screen updates during rapid typing

In Emacs editing mode on Unix, rush combines intermediate redraws when you append a character at the end of the line and another printable ASCII character is already in the editor buffer. It still interprets each key and records each edit for undo separately.

The display refreshes at the end of the buffered input and before a control character, escape, or multibyte character. rush never waits for more input to refresh. A single keystroke appears immediately. When several characters arrive together, you may not see every intermediate preview.

## Preview scope and limits

The general [preview implementation](../../src/live.rs) uses the input line, session aliases, and built-in definitions. It recognizes quoting, escapes, leading options, `--`, pipeline stages, and redirections from the syntax. It does not evaluate variables or expressions, resolve the actual executable, or check the meaning of every option. Targets are shown before argument expansion. The preview cannot guarantee the effects or success of a command.

- The only file access for explanations is the optional [kubeconfig check and refresh](design.md). Neither previews nor Tab completion launch commands, read standard input, contact services or write files.
- The general scanner handles up to 4,096 bytes and 96 words and operators combined. It checks a 5 ms budget at token boundaries. Limits can replace the explanation with `上限超過のため省略` or suppress candidates. The Kubernetes lookup uses the remaining time. Tab searches have a separate budget.
- The target and explanation normally share a 120-character budget. A production target wraps in full even if it exceeds that budget. The hint shows `PROD` and the target in red (plain text with `NO_COLOR`), including when a command overrides a non-production context. Overlong non-production labels become a warning instead of a partial name. Shortened explanations end in `…（部分表示）` (partial display).
- rush generates the explanation for the current edit synchronously. The kubeconfig reader has a separate worker and cache. Time budgets exclude terminal rendering and do not guarantee response times.

## Verify the behavior

```sh
cargo test --bin rush live::
cargo build --bin rush
python3 tests/live_pty.py
```

The [pseudo-terminal test](../../tests/live_pty.py) runs in a temporary directory with stand-in commands that log invocations and a named pipe that blocks when opened for reading. Without sending Enter, it checks Tab completion, previews, and responsiveness after further edits. It also verifies that the stand-ins never run, target contents and permissions stay unchanged, and no output files appear.
