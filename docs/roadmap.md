# rush ロードマップ

[ドキュメント一覧](README.md) · [設計方針](design.md) · [検証記録](reports/README.md)

## 次回のリファクタリング

- [ ] macOS の既定起動を安定して 4 ms 以下にする。[Rust 2024 統合時の測定](reports/startup-measurements.md)は全体の中央値が 4.419 ms で、3 セットとも未達。起動経路を見直し、[測定手順](distribution.md#起動速度の測定)に沿って、61 回 × 3 セットの各中央値と全 183 回の中央値を再判定する。IQR・p95・初字・外部起動・編集・補完も比較する。

## 現在地

[Issue #19](https://github.com/smirror/rush/issues/19)：[関数化と再利用](composition.md)（関数の捕捉、バイト入力、配列展開、文字列連結、失敗伝播、逐次反復）。[検証結果](reports/composition-verification.md)

[Issue #18](https://github.com/smirror/rush/issues/18)：[対話から引数付きスクリプトへ](automation.md)（実行結果の再利用、argv、Alt+L、各段の終了理由、非実行検査、NUL 区切り、型別補完）。[検証結果](reports/automation-verification.md)

Phase 8〜10 の実装は [操作ガイド](interactive.md)、[検証と未達項目](reports/interactive-verification.md)、[性能測定](reports/interactive-performance.md) を参照。起動 4 ms は判定条件であり、改善率だけでは達成としない。

- Phase 8：`d932772` AppKit 遅延読み込み、`329fe20` 大量ファイル補完、`10627a7` 危険操作と型の診断。
- Phase 9：`67a87ed` 履歴検索とあいまい補完、`f1ddc9c` Git・移動履歴、`f0ca592` 複数行と構文強調、`6bca362` 設定再読込。
- Phase 10：`f790c13` タイムライン・パイプ表示、`15ea8dc` 表、`51ee3a1` 保存・復元、`d22c41f` 画像の拡縮・並列比較、`d7c109c` sh・zsh の移行。

## Phase 0〜7 の記録

Phase 0〜4 の初期実装に続き、Phase 5〜7 の日常操作・入出力・移行機能を実装した。macOS と Linux（aarch64 コンテナ）で動作を確認した。全 CLI や端末を網羅するものではない。以下は macOS での完了条件と検証方法。テストは [README の手順](../README.md) で実行できる。[Phase 0〜4 の検証記録](reports/verification.md)と [Phase 5〜7 の検証記録](reports/daily-verification.md)を参照。

### Phase 0 — 対話の基準点（`3cd8eef`）

- [x] ビルド・引用付き引数・単一コマンド・2 段パイプ・組み込み・失敗後の復帰。
- [x] `cargo run` から `cd`、`pwd`、`printf '%s' 'a b' | wc -c` → `3`、`exit` を確認。引用符や末尾のパイプが未完成のとき、先頭の `mkdir` も実行しない。

### Phase 1 — 実行とジョブ（`235b240`、`9924911`、`cad3416`）

- [x] [Runtime](../src/runtime.rs) を端末から分離。多段パイプ、リダイレクト、`&&` / `||` と `&` を実装。
- [x] [実行テスト](../tests/shell.rs) で非 UTF-8 を含む 200,000 バイトの 3 段転送、追記・標準エラー・短絡、`yes | head -n 1 | wc -l` の途中終了を確認。
- [x] [jobs_pty.py](../tests/jobs_pty.py) で `jobs`、`wait` 後の PID 消失、Ctrl+Z、`bg`、`fg`、Ctrl+C と入力復帰を確認。
- [x] `6c4d71f`、`06e09fd` で前面の端末を読む処理と、接続待ちになる FIFO の非同期実行を修正。単独および 3 段の停止・入力再開、FIFO での `&`、`spawn`、中断を検証。
- [x] `eeb1083` で対話中の `wait` を Ctrl+C で中断し、ジョブとセッションを維持。前面・バックグラウンド・標準入力が端末でない場合の親シェルの操作を PTY で確認。
- [x] `ee84c05` でスクリプトと同期実行する子のグループを統一。親が rush / Bash の PTY で停止・再開・割り込み・回収と、停止中に次の文が動かないことを確認。
- [x] 起動、入力、外部コマンド実行の[基準値](reports/performance.md)を記録。

### Phase 2 — 入力中の説明（`6292db4`）

- [x] [live.rs](../src/live.rs) に引数位置・型ごとの固定候補、診断、権限と削除対象の説明を実装。時間・サイズの上限で中断し、編集ごとに現在の行から作り直す。
- [x] [live_pty.py](../tests/live_pty.py) で Tab、未完成入力、再編集を確認。Enter 前に代替コマンドを起動せず、対象の内容・権限を変えず、リダイレクト先を作らず、名前付きパイプで待たない。対象の列挙や外部への通信はしない。[対象範囲](live.md)

### Phase 3 — 言語と実行結果（`db403c3`、`bd34d75`）

- [x] [言語仕様](language.md) に引用、展開、条件、関数、非同期処理と結果変換を記載。[language_pty.py](../tests/language_pty.py) で同じパイプを対話とスクリプトに使用し、`let`、分岐、反復、関数で空白を含む引数を保持。
- [x] `de10e05` で対話中の Ctrl+C を関数と反復に伝播。後続コマンドを起動せずにプロンプトへ復帰し、通常の終了コード 130 とは区別することを PTY で確認。
- [x] [言語テスト](../tests/language.rs) で待機・中断、出力とエラーの分離、終了コードと実行時間、バイト・行・文字列・JSON 変換を確認。不正な JSON は変換エラー。9,000,000 バイトは通常パイプで転送でき、結果捕捉時のみ上限で拒否する。

### Phase 4 — 結果と画像の再利用（`54d80de`、`6d83df1`）

- [x] [ワークスペース](workspace.md) で結果を名前付きで保持し、比較、引数・一時ファイルとして再利用。短絡した分岐では展開せず、同一行で直前に固定した結果も使える。
- [x] [workspace_pty.py](../tests/workspace_pty.py) でスクロールバックを消す制御列がないこと、PNG の貼り付けとファイル入力の一致を確認。`xterm-kitty` 条件では画像命令、`xterm-256color` 条件では寸法とバイト数を確認。この段階では端末エミュレーターの画素描画は未検証。Phase 7 で別途確認した。
- [x] [性能比較](reports/performance.md) にリリースビルド、プレビュー有無と Bash の値を記録。入力応答の退行も含めて評価。

### 独立ツール — sh からの移行（`a241ebf`）

- [x] [rush-migrate](migration.md) で対応範囲の差分と変換結果を表示。[比較テスト](../tests/migration.rs) で `/bin/sh` と rush の引数、出力、エラー、終了コードを照合。`eval`、動的な読み込みなどは行番号と理由を示し、不完全なコードは出力しない。

### Phase 5 — 日常のシェル操作

- [x] `362b850`、`a6bbd6b`：[起動設定と別名](daily.md)、環境変数、PATH、実在コマンドとパスの補完、glob、起動エラー診断。隔離した HOME での再起動も確認。

### Phase 6 — 入力支援と応答時間

- [x] `0e36aaa`、`6a3148b`：[作用と型の説明](live.md)、履歴候補と成功・失敗プロンプト。未確定時の非実行と候補の採用・取消を確認。
- [x] `df13e70`、`9af5b5c`、`ad8ed93`：[変更前・変更後の測定](reports/daily-performance.md)、長い行の処理と macOS での単独コマンド起動を改善。

### Phase 7 — 比較表示、画像、移行、Linux

- [x] `917550f`：[結果の並列表示・PNG 取り込み](workspace.md)。専用ペーストボードとファイル・Base64 を比較し、iTerm2 と Apple Terminal で実際の表示を確認。
- [x] `bbde884`：[sh 移行](migration.md)に空白区切りの転送と条件演算子を追加。変換前後のファイルも照合。
- [x] `8fa4801` で Bash 5 の制御文字処理を修正。`d985351` を Linux aarch64 でビルドし、Rust 47 件と PTY 5 本、debug / release のスクリプト実行を確認した。
- [x] `2a826de`・`2ad40c2`：クリップボードの明示指定と補完のマウント判定を修正。[再検証](reports/daily-verification.md)で macOS 51 件、Linux 50 件、両 OS で各 PTY 5 本に合格。
- [x] `36c169c`：[削除の確認指定](live.md)の優先順位を修正。最終検証は macOS 52 件、Linux 51 件、両 OS で各 PTY 5 本に合格。
