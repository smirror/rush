# Issue #18 の検証記録

## 変更前（8a57ff4）

macOS arm64、Rust 1.99.1。`cargo build --release --locked --offline --bins` 後、`env -u RUSH_NO_PREVIEW python3 -B tools/bench.py -n 61` と `python3 -B tools/bench_completion.py`（3,000 件、15 回）の PTY 測定。単位 ms、中央値（四分位範囲）。

| 版 | 起動 | 初字 | 外部起動 | 512文字編集 | Tab |
|---|---:|---:|---:|---:|---:|
| 変更前 rush |4.3426 (.2774)|.0257 (.0125)|1.2464 (.1523)|.0382 (.0088)|1.4896 (.1644)|
| 同回 Bash |5.6796 (.4298)|.0185 (.0085)|2.2420 (.2420)|.0993 (.0156)|—|

Issue 作成時に同版の一時 HOME で確認：`let r = printf '[1,2]'` → `table r json` は未固定で終了 1。追加引数付きの起動も usage で 1。`let r = false | cat` は status 0 で flow に各段の成否なし。`printf started > marker` の次の行の `let r = true && printf done` は marker 作成後に終了 2。標準入力に `input` を与えると cat は 5 バイト、捕捉した cat は 0 バイト。隔離 Git の `git ls-files -z` を `.lines()` で処理すると NUL を含む引数で失敗した。
