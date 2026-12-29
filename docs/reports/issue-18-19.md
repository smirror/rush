# 対話から自動化・関数化へ：13項目の再検証

[検証記録一覧](README.md) · [対話とスクリプト](../automation.md) · [関数と逐次入力](../composition.md)

基準は `main` の `886d330233985d1d46f71e0f44038640d33d2ad8`。両 Issue に挙がった機能はすでにあり、境界条件で不一致を再現した。以下のファイル名は実装が `src/`、試験が `tests/` からの相対パス。「既存」は今回の変更がなくても条件を満たすことを再検査した項目。

## 検証結果

実装 `cb36678` に中断後の記述子検査を追加した `3ce3a317616d9daf82e4c41969429a36a46fa1d0` で、以下の13項目を両 OS とも再検証した。Rust は両環境とも 1.101.0。子プロセスで再実行した単体試験は重複計上していない。

| 環境と実行手順 | Rust 試験 | 集計例 | 対話試験 |
|---|---:|---|---|
| macOS arm64：`python3 -B tools/regression.py` | 84件合格 | debug / release 一致 | debug の全13 PTY 合格 |
| Linux：`python3 -B tools/linux_regression.py --without-lints` | 83件合格 | debug / release 一致 | debug の全13 PTY 合格 |

両環境で `cargo check --all-targets` を実施し、fmt と Clippy（警告もエラー）は macOS で実施。Linux は通信を遮断した既存の最小イメージを使用。テスト後にコンテナと隔離したソース・キャッシュの消滅を確認した。起動速度と実環境への反映は検証対象外。

- `automation_pty.py` の `parity` で対話とファイルに同じ本文を渡した。引数の区切りと出力が一致し、成功例・失敗例とも取得は各1回。失敗例でも両出力の NUL・非 UTF-8・末尾 LF を保持し、段順は17と0、最終値は0。非 UTF-8 のスクリプト引数は最初の書き込みより前に拒否した（`automation.rs`）。
- `tools/check_composition.py` の `measure` で旧記法と新記法の4ファイル集計を比較。各環境の両ビルドで引数列、2処理への入力、両出力の計5列がバイト単位で一致した。
- `composition_pty.py` で記述子上限を32にし、同じ rush プロセスで `<<<` の読み手と `stream` の送信側をそれぞれ32回、1 MiB の入力を送信中に Ctrl+C で中断した。毎回子 PID の消滅とプロンプトへの復帰を待ち、rush 本体の記述子を直接数えた。macOS（`proc_pidinfo`）と Linux（`/proc/PID/fd`）の両方で、開始時は5、64回の各中断後もすべて5。両系列の直後に元の 1 MiB を再送できた。続いて不正な UTF-8 による失敗を32回繰り返しても5のままだった。
- 部分停止を macOS の debug 版で再現した。下流が1バイト読んで自身を停止する同じパイプを送信側／反復本体の順に実行した。基準版 `886d330` は両方とも3秒でタイムアウトし、停止状態 `T` の子を試験側が終了させて回収を確認。修正版 `9fe9836`（`3ce3a31` と同一の実装）は外部からの介入なしにそれぞれ終了値2／1で戻り、関係する子の PID はすべて消滅した。後続の書き込みもなかった。

## [#18](https://github.com/smirror/rush/issues/18) 対話から引数付きスクリプトへ

| 項目 | 実装 | 試験と判定内容 |
|---|---|---|
| 1. 結果の固定 | `shell.rs` の `PinFrom`、`workspace.rs` の `pin`（既存） | `automation.rs` の `reuse_captured_bytes_once` と `pin_limits_preserve_existing_bytes`。直接捕捉と await で各1回、両出力の NUL・非 UTF-8・末尾 LF と終了値17を保持。16枠・4 MiB 超で既存データ不変。 |
| 2. `argv` | `main.rs`、`language.rs` の `set_argv`（既存） | `automation.rs` の `argv_is_not_shell_syntax` と `issue_report_changes_only_arguments`。空引数・改行・記号・引数なし。空白を含む JSON ファイルを含め同じスクリプトで各1回だけ取得し、表と反復で再利用。 |
| 3. Alt+L | `live/toggle.rs`、`live.rs` の `scan` | `automation_pty.py` の `toggle`。履歴、引用、転送順、標準入力と捕捉上限の表示、再操作での復元、条件列や別名での拒否、確定前のファイル不存在。 |
| 4. 各段の終了理由 | `runtime.rs` の子の回収、`timeline.rs` の `track` と `show`（既存） | `automation.rs` の `stage_order_and_reason_are_independent_of_pipeline_status`。`false` から `cat` へ渡して段順は 1,0、最終値0。未回収・逆順終了・exit 143 と SIGTERM を区別し、`yes` の早期停止で短絡を変えない。 |
| 5. 非実行検査 | `main.rs` の `--check`、`language.rs` の `check`、`live.rs` の `check_edit` | `automation_pty.py` の `static_check`。2行目の捕捉と条件列、関数内の `return`、分岐で診断を照合。書き込みなし、未定義名・glob・FIFO は評価せず、検査元の FIFO とリンクは拒否。 |
| 6. NUL 区切り | `language.rs` の `paths0()`（既存） | `automation.rs` の `nul_paths_preserve_git_order_and_never_substitute_invalid_names`。一時 Git リポジトリの `ls-files -z` と各引数をバイト比較。空入力・末尾の区切り・不正 UTF-8 と通常パイプの透過性を確認。 |
| 7. 型別 Tab | `live/typed.rs` の `statement` と `argument` | `automation_pty.py` の `typed`。固定名・記録番号・ジョブ・結果フィールドを比較。ファイル名との衝突、解除、回収、再代入、未知型、引用、別名を検査。補完時に値を表示しない。 |

## [#19](https://github.com/smirror/rush/issues/19) 関数化と再利用

| 項目 | 実装 | 試験と判定内容 |
|---|---|---|
| 1. 呼び出し先 | `dispatch.rs` の `resolve`、`shell.rs`、`language.rs` の `command_expr` | `composition_pty.py` の `dispatch`・`collisions`、`functions_pty.py` の `quoted_atoms`・`pin_collision`。関数・別名・明示パス、起動回数、捕捉・通常実行の一致、未対応時の未起動。 |
| 2. バイト入力 | `shell.rs` の `resolve`、`runtime.rs` の `launch` | `composition_pty.py` の `byte_input`・`handoff`。1回の取得から stdout・stderr・固定結果を再利用。空・8 MiB・途中終了・競合・Ctrl+C・継承パイプを検査。 |
| 3. 配列展開 | `language.rs` の `spread`、`parser.rs` の `resolve_with`、`shell.rs` の `execute` | `composition_pty.py` の `spread`・`provenance` と `functions_pty.py` の `resolved_spread`。空文字・改行を保ち1回起動。空配列・非スカラー・OS 上限と、配列での固定名や実行先の選択を拒否。 |
| 4. 連結 | `language.rs` の `parts`（既存） | `composition_pty.py` の `compose` と `functions_pty.py` の `resolved_spread`。オプションとパスを再解釈せず1引数にし、配列を続けても境界を保つ。 |
| 5. 失敗伝播 | `language.rs` の `execute` と `command`（既存） | `composition_pty.py` の `failure` と `functions_pty.py` の `short_circuit`・`resolved_spread`。関数・反復の後続書き込みを抑止し、終了値37、変換エラー、最終段基準を区別。 |
| 6. 逐次反復 | `shell/stream.rs` の `Producer`、`runtime.rs` の `Progress::state` | `composition_pty.py` の `stream` と `binary_pty.py` の `records`。最初の応答を待つ送信側、16 MiB、区切り・1 MiB 境界、異常終了・部分停止・割り込み、子の消滅と記述子の再利用を確認。 |

## 基準版での再現と変更点

- **#18.3**：`echo` に96個の単語を続けて Alt+L を押すと、説明の上限を超えているのに `let r = ` が付いた。捕捉の追加時は演算子や転送も数え、96トークンを超えたら元の行を保持する。
- **#18.5**：`fn f {` の次の `return 23` に「関数内専用」と表示し、`return 256` でも範囲違反を示さなかった。Enter と Ctrl+J のどちらでも、未確定のブロックを検査用にだけ閉じて同じ構文検査を通す。上限を超えた文脈は検査を省略する。
- **#18.7**：`let job = spawn true` の後に `try: await jo` で Tab を押しても候補が出なかった。`$` 付きのジョブ、結果の `len()` にも対応。`<<<` では文字列に変換する `.text()` を勧めない。
- **#19.1**：引数を出力する関数 `show` に対し `let r = (show > out\> "end\").text()` で閉じ括弧がないと誤判定した。パス中のエスケープ済み記号と転送演算子を区別し、直接呼び出しと同じくファイル `out>` に末尾のバックスラッシュまで書く。
- **#19.3**：`alias pin record` の後の `pin ...$argv` は外部コマンドなのに構文エラーになった。逆に、別名から組み込み `pin` に1要素を渡すと引数不足として次の行へ進んだ。固定名とコマンド名の制約は呼び出し先を決めた後、引数の個数を検査する前に適用する。
- **#19.2・6**：1 MiB を `<<<` で供給し、下流が1バイト読んで自身を停止すると、他の段は書き込み待ちになり全段停止を待つ処理が戻らなかった。`fg` で再開できない逐次反復の送信側と同期本体は1段の停止で中断し、回収まで待つ。停止時は送信側で終了値2、本体の `try:` で1。通常のジョブ制御は変更しない。
