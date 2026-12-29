# Issue #18 の検証記録

## 変更前（8a57ff4）

macOS arm64、Rust 1.99.1。`cargo build --release --locked --offline --bins` 後、`env -u RUSH_NO_PREVIEW python3 -B tools/bench.py -n 61` と `python3 -B tools/bench_completion.py`（3,000 件、15 回）の PTY 測定。単位 ms、中央値（四分位範囲）。

| 版 | 起動 | 初字 | 外部起動 | 512文字編集 | Tab |
|---|---:|---:|---:|---:|---:|
| 変更前 rush |4.3426 (.2774)|.0257 (.0125)|1.2464 (.1523)|.0382 (.0088)|1.4896 (.1644)|
| 同回 Bash |5.6796 (.4298)|.0185 (.0085)|2.2420 (.2420)|.0993 (.0156)|—|
| b4e7d23 rush |4.5503 (.5848)|.0285 (.0180)|1.3088 (.2785)|.0365 (.0110)|1.5177 (.1096)|
| 同回 Bash |5.7997 (1.1136)|.0163 (.0096)|2.3752 (.3870)|.0994 (.0221)|—|

同じ測定手順で既定起動は +.2077 ms、初字 +.0028、外部 +.0624、編集 −.0017、Tab +.0281。補完先は両回とも `fixture-unique/`。**起動4 ms は未達**。同回の Bash も起動と外部実行が遅く、ばらつきが増えた項目もあるため、差の全てを追加機能に帰属させない。[起動最適化](interactive-performance.md)は別課題。

Issue 作成時に同版の一時 HOME で確認：`let r = printf '[1,2]'` → `table r json` は未固定で終了 1。追加引数付きの起動も usage で 1。`let r = false | cat` は status 0 で flow に各段の成否なし。`printf started > marker` の次の行の `let r = true && printf done` は marker 作成後に終了 2。標準入力に `input` を与えると cat は 5 バイト、捕捉した cat は 0 バイト。隔離 Git の `git ls-files -z` を `.lines()` で処理すると NUL を含む引数で失敗した。

## 実装と検証（b4e7d23）

[自動化の統合テスト](../tests/automation.rs)、[疑似端末](../tests/automation_pty.py)、[言語試験](../tests/language.rs)で以下を確認した。

1. `b4d3251`：同期と `await` で取得コマンドの起動印は各1回。終了17、stdout と stderr の NUL・非 UTF-8・末尾改行が固定後も一致。17件目、4 MiB＋1バイト、誤った型を拒否し既存データ保持。
2. `03bd88b`：10引数の順序・境界と0件、同一スクリプトに June と July の入力を別々に渡し各1回取得、各値が表と反復の両方に出現。最初の試験では取得回数計測用 PATH に printf がなく、試験用ディレクトリの後にシステムの PATH を加えて修正。`parity` は同一のパイプを対話とファイルで実行し、引数の NUL 区切り記録・起動印1回・JSON 本文・表・反復・終了0を比較。
3. `c599e0f`：Alt+L で引用、`2>&1 > out` の順序を維持し、再操作で復元。確定前は out を作らない。履歴、先頭入力 `null` / `<file`、捕捉上限の表示、条件列の非変換を照合。
4. `d44844e`：`false | cat` は順に1・0で全体0。後段先行、未回収、通常終了143と SIGTERM の区別、`yes | head` と短絡、既存の前面・停止・待機試験を確認。
5. `23fdcf7`：先行行の marker を作らず2行目と理由が編集時・`--check` で一致。不正な式・転送・名前、関数本体、分岐を検査。未定義名や glob、FIFO、read は実行せず未判定。Ctrl+C 後のプロンプトを再描画と区別するため試験では編集終了を待つ。
6. `229b233`：隔離 Git の6件（空白、改行、`-e`、`*`、`@`、猫）を引数から NUL 区切りに戻して完全一致。空出力は0件、非 UTF-8 は先行要素の反復前に拒否、同じデータは通常パイプで一致。
7. `cac302b`・`b4e7d23`：[型別補完](../src/live/typed.rs)の単体試験と PTY で、固定名・記録番号・未回収変数・結果フィールド、ファイル名との衝突、削除・回収・再代入後、未知型、引用と複数行を確認。本文を候補に含めない。候補なしのベルで分かれる表示は再描画して照合。括弧内のコマンド引数には式を閉じる `)` を補わない。

## 環境と再現手順

`cargo fmt --all --check`、`cargo check --all-targets`、`cargo clippy --all-targets -- -D warnings` が macOS で合格。`cargo build --bins`、`cargo test`、`cargo build --release --bins` と README の全 `tests/*_pty.py` は両 OS で合格。Cargo のビルド・検査・試験には `--offline --locked` を指定。Rust は macOS 75 件（35+4+6+13+9+8）、Linux 74 件（34+4+6+13+9+8）。専用ボードの子プロセス内テストは二重計上しない。PTY は各8本、実端末の画素の再検査ではない。macOS は[ガイド](automation.md)から JSON とスクリプトを抽出して debug / release で検査・実行し、いずれも A B と猫が各2回出た。

Linux 7.0.14-linuxkit aarch64、Rust 1.100.1。ローカル `rust:bookworm`（digest `sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d`）、`--network none --pull=never --rm`。Cargo.lock のハッシュを照合したキャッシュとソース・試験のみを一時領域から読み取り専用で渡し、コンテナ内でビルド。両版の `--check` と引数付き JSON 例を確認。コンテナ、一時領域の消失と Docker Desktop の停止を確認した。
