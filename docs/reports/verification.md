# Phase 0〜4 の検証記録

[検証記録一覧](README.md) · [対話性能](performance.md) · [ロードマップ](../roadmap.md)

## 公開範囲

今回の作業で承認を受けて通常 push したのは Phase 0 の 5 コミット（`382cb61..3cd8eef`）。以下はジョブ制御と FIFO の修正後に Git と GitHub API で照合した**当時の記録**。再開時にはリモートの状態が変わっていた。

```console
$ date -u +%FT%TZ
2026-12-28T03:38:34Z
$ git remote get-url --all origin
https://github.com/smirror/rush
$ git remote get-url --push --all origin
https://github.com/smirror/rush
$ gh api user --jq .login
smirror
$ gh api repos/smirror/rush --jq '[.full_name,.owner.login,.permissions.push]'
["smirror/rush","smirror",true]
$ git ls-remote origin refs/heads/main
3cd8eef02767264e5b66377bbd1dc5413ab46784	refs/heads/main
$ gh api repos/smirror/rush/git/ref/heads/main --jq .object.sha
3cd8eef02767264e5b66377bbd1dc5413ab46784
$ git rev-parse HEAD
06e09fddef0fc410620f67ca41f3d2bb81ef1d8d
```

端末の所有権と `wait` の修正後にも再照合した。

```console
$ git rev-parse HEAD
eeb1083f8815051c0b02114d50c0c5feccf078f7
$ git ls-remote origin refs/heads/main
3cd8eef02767264e5b66377bbd1dc5413ab46784	refs/heads/main
```

### 再開後の照合

再開時には `origin/main` が `3ff906e`（Phase 0 から 15 コミット先）を指していた。追跡 ref の reflog には `update by push` とあるが、誰が更新したかは未確認。再開後は push も巻き戻しも行わず、ローカルで修正した。修正後の照合結果は次のとおり。

```console
$ git remote get-url --push --all origin
https://github.com/smirror/rush
$ git ls-remote origin refs/heads/main
3ff906eb77a31004f3a3fe0820563a59aa688138	refs/heads/main
$ git rev-list --count 3cd8eef..3ff906e
15
$ git rev-parse HEAD
ee84c0566ec9779641c373b793c5df38957bdb09
```

## 回帰検証（macOS、`de10e05`）

`cargo fmt --all --check`、`cargo check --all-targets`、`cargo clippy --all-targets -- -D warnings`、`cargo test -q`、`cargo build --bins`、`cargo build --release --bins` はすべて終了コード 0。Rust テストは rush 15、rush-migrate 4、言語 11、移行比較 6、シェル 8 の計 44 件合格。性能測定は[測定記録](performance.md)を参照。

```console
$ for f in tests/*_pty.py; do python3 -B "$f" || break; done
PASS: & jobs wait reaping, Ctrl-Z bg fg Ctrl-C and terminal recovery
PASS: foreground stdin before/after Ctrl-Z and fg, single and three stages
PASS: FIFO reader &, spawn input/output, wait, cancel and prompt recovery
PASS: Ctrl-C interrupts wait only; session, job and subsequent wait survive
PASS: foreground script reads stdin; background and null-stdin preserve Bash tty
PASS: nested rush under rush/Bash, stop blocks next statement, fg, interrupt and reap
PASS: Ctrl-C cancels the current function and loop, not the REPL or ordinary exit(130)
PASS: same pipeline, let, function, if/for on PTY and in script
live PTY: OK
workspace: xterm-256color OK
workspace: xterm-kitty OK
```

[tests/jobs_pty.py](../../tests/jobs_pty.py) は読み取りごとに 5 秒の期限を設け、セッション終了時に一時ディレクトリの削除も確認する。

- `6c4d71f`：先頭の子自身が `exec` 前に端末を取得する。端末を読む単独コマンドと 3 段パイプの両方で、前面グループを検査し、1 行目の入力、Ctrl+Z、`jobs` の停止表示、`fg`、2 行目の入力、EOF、シェルへの復帰を確認した。
- `06e09fd`：リダイレクト先を開く処理を子の専用入口に移した。隔離した FIFO で `cat < fifo > result &` と `let reader = spawn cat < fifo` のプロンプトが返った後に初めて書き手を起動し、結果を検査した。読み手のいない書き込み側の `spawn` と、接続待ち中の `cancel`（137）も確認した。

- `eeb1083`（`interrupt_wait`）：修正前は `wait` 中に Ctrl+C を送ると PTY が EOF になった。修正後は FIFO を待つ単独・2 段の両方で、不明な ID の診断、割り込み後の失敗表示、セッション変数と同じ PID のジョブの存続を確認した。FIFO へ書き込んで再度 `wait` すると、出力が届き、ジョブ一覧から消えた。
- `eeb1083`（`parent_ownership`）：ジョブ制御が有効な対話型 `/bin/bash` からスクリプトを起動した。前面では子が端末を読み、その後は親が入力できた。バックグラウンドでは標準入力が端末の場合と `/dev/null` の場合を試し、子の実行中も前面のプロセスグループが親のままであること、親の入力・子の待機と終了が正常なことを確認した。

- `ee84c05`（`nested_scripts`）：修正前は `rush slow.rush &` → `fg %1` の後も子が前面にならず、5 秒の期限を超えた。修正後は親が rush / Bash、前面起動 / 背景から `fg`、単独 / 多段 / `let` / `pin` を組み合わせた 7 例が合格。6 例では Ctrl+Z 後に `jobs` と `ps` でスクリプトと子の停止を確認し、再開した子の終了前まで次の文がファイルを作らないことを検査した。残る 1 例は `fg` 直後に Ctrl+C。正常終了時だけ次の文が動き、割り込み時は Bash で終了コード 130 を観測した。全例で子の PID 消失、ジョブ一覧からの削除、親の端末入力復帰を確認した。

- `de10e05`（[language_pty.py](../../tests/language_pty.py) の `interruptions`）：修正前は関数内で Ctrl+C を送っても後続コマンドが実行され、成功プロンプトに戻った。修正後は一時ディレクトリ内のファイルと起動記録で、関数の後続文、反復の次の回、`||` / `&&` の右辺が実行されないことを確認。パイプの最終段が成功しても途中の SIGINT を検出し、中断した `let` は既存値を保持する。プロンプトで次の命令が動き、シグナルではない `exit(130)` の後は関数が続行した。

画像の検証は PTY 上でのデータと表示命令の確認であり、実端末エミュレーターでの描画の確認ではない。
