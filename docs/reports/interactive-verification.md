# Phase 8〜10 の検証記録

[検証記録一覧](README.md) · [対話性能](interactive-performance.md) · [対話操作](../interactive.md)

変更前 `00233d7`、実装 `d7c109c`。これは [Phase 5〜7 の結果](daily-verification.md) とは別の検証である。`f31b1fd`（実装・試験は `d7c109c` と同じ）で Linux の実行を確認した。macOS の既定起動は初回 61 回で 4.1990 ms、追加確認では 3 セット各 61 回とも中央値が 4 ms 以下だった。 [操作ガイド](../interactive.md)と[測定条件・結果](interactive-performance.md)を参照。

## 大量の変更がある場合の Git 表示（`0fc00b8`）

- [隔離 PTY](../../tests/interactive_pty.py) の `navigation` で `topic` ブランチに 4,096 件の長いパスを `git update-index --index-info` で登録し、状態出力 1,219,549 バイトを確認。修正前は Git がパイプへの書き込みを完了できず、415.9 ms 後に `[topic*]` なしで戻った。修正後の全体試験では macOS 38.3 ms、Linux 10.7 ms で `[topic*]` が表示された（debug 各 1 例。反復比較は[性能記録](interactive-performance.md)）。外部フィルターの設定時と壊れた設定ではラベルが消え、正常な設定に戻すと再表示。入力中に状態が変化しても次のプロンプトまで反映されない。
- [Git 取得](../../src/navigation.rs) は既存の nix の `poll` 機能を使い、子の実行中に標準出力を読み、先頭 4 KiB 以外を捨てる。出力待ち、読取、EOF 後の終了待ちに共通の期限を使い、失敗時はプロセスグループを停止し子を回収する。`git_output_is_bounded_and_timeout_discards_partial_results` で非ゼロ終了、100,000 バイト出力の保持上限、一部出力後と出力を閉じた後の停止でタイムアウト時に結果を返さないことを確認。
- macOS fmt、check、Clippy、Rust **67 件**（34+4+12+9+8）、Linux Rust **66 件**（33+4+12+9+8）、両 OS の全 7 PTY と debug / release ビルド、Linux 両版のスクリプト照合に合格。下記と同じネットワーク遮断条件で、依存の追加取得なし。Docker Desktop 停止、コンテナ・一時領域消失を確認。表示処理のうち画像部分は変わらず、実端末の根拠は下記の実測を使用。

## 複数行の Tab 補完と候補の抑止（`1cd98b8`）

修正前に `let x = 'abc` でコマンド候補が返ることと、`echo one` → Ctrl+J → `cat ,wsm` の Tab が完了しないことを再現した。[入力支援](../../src/live.rs)では、カーソル行の先頭からカーソルまでだけを解析し、置換位置はバッファ全体でのバイト位置として返す。補完対象外の式を空のコマンドと区別し、候補生成前に戻る。

- `tab_is_line_local_but_replaces_at_a_buffer_byte_offset` は Unicode を含む先行行、閉じた式、後続行のあるカーソル位置、引用、コメント、値、式の接尾辞、候補なしの組み合わせを検証。
- [対話試験](../../tests/interactive_pty.py) `multiline_tab` は隔離 HOME で通常行と閉じた式に続くファジー補完、先行行の実行結果、転送先 `result).text()` の完全一致、確定前と隣の既存ファイルの無変更を確認した。単一・二重引用内、閉じた式の末尾で Tab を押しても入力値は変わらなかった。
- macOS は fmt、check、Clippy、Rust **66 件**（33+4+12+9+8）、Linux は Rust **65 件**（32+4+12+9+8）合格。両 OS の debug / release ビルドと全 7 PTY、Linux の両版のスクリプトが合格。下記のローカルイメージと依存のみを使い、ネットワークを遮断。試験領域とコンテナの消失、Docker Desktop の停止を確認した。[この版の性能](interactive-performance.md)は再測定し、起動中央値は既定で 4.6579 ms と未達。画像描画には変更がないため、実端末については下記の既測定結果を用いた。

## コマンド式の監査指摘に対する修正と検証（`db1ed74`）

補完側ではパイプラインだけを意識して名前を保護していたため、先に評価される式の区切りが残っていた。説明側でも外側の文と実行される部分の区別が不十分だった。どちらも言語処理とパイプライン処理の境界で検証した。

- `402b897`：[補完](../../src/completion.rs)は括弧・ブロック記号などもエスケープし、末尾の空白を保護する。9 例で実行時の `command_expr` と `parser::parse` に通し、式の接尾辞と転送先が意図どおり分離されることを確認。[隔離 PTY](../../tests/interactive_pty.py) では `victim).text()`、`report).json()`、`plain` に対し Tab 後の入力行と確定前の無変更を確認。利用者が閉じ括弧と `.text()` を追加して確定すると、候補のファイルだけに `data` と LF が書き込まれた。既存の `victim` は元のまま、`report` は作成されなかった。
- `db1ed74`：[言語層](../../src/language.rs)で値・コマンドの区別と引用・エスケープを尊重する閉じ括弧の判定を共用。[対話説明](../../src/live.rs)は `let`、`spawn`、括弧、`if`、`for` の実行部分を対象とする。[言語試験](../../tests/language.rs)で 5 例を実行せず記録用 Host に渡し、プレビュー部分と評価器が受け取るコマンドを比較。単体試験には一致・競合・未知、誤警告を避ける文字列や比較式も含めた。[live PTY](../../tests/live_pty.py) では直接指定と別名の `-i` / `-rf` の優先順位、未知の指定、下流の型注意を照合。Enter を送らず、対象とモードは不変、起動印・転送先の作成なし、FIFO 待ちなし。
- macOS fmt、check、Clippy、Rust **65 件**（32+4+12+9+8）、Linux Rust **64 件**（31+4+12+9+8）、両 OS の debug / release ビルドと全 7 PTY、Linux 両版のスクリプトが合格。Linux は下記と同じくローカルのイメージ・依存だけを使ったネットワーク遮断環境。試験領域・コンテナ消失、Docker Desktop 停止を確認。画像描画の実装は変わっておらず実画面の結果は下記を参照。起動は [別途の回帰測定](interactive-performance.md) と以前の 183 回の判定を区別した。

## 再監査指摘の修正後（`9dafbc9`）

- `184166b`：[ファイル補完](../../src/completion.rs)は名前が `2` だけのファイルも `./2` として挿入する。[隔離 PTY](../../tests/interactive_pty.py) で `cat ,2>out` と `cat ,2>>out` の転送直前にカーソルを移動して Tab を送り、表示が `cat ./2>out` と `cat ./2>>out` になることを確認。実行後の `out` は NUL を含む元ファイルの 1 回分、追記後は 2 回分で、端末への内容の漏れもない。明示した `cat 2 2>errors` は標準出力に内容を表示し、標準エラーの転送先は空だった。
- `9dafbc9`：[入力説明](../../src/live.rs)で `pin NAME` の内側の実行コマンドを特定して別名を一度展開し、通常と同じ警告・確認指定・型診断を行う。[live PTY](../../tests/live_pty.py) でパス指定、`rm -i` と後続の `-rf`、`rm -rf` と後続の `-i`、`pin` 自体の別名、`gzip` と `jq` の接続を照合した。Enter は送らず、対象の内容とモードが不変、出力ファイルや起動印はなく FIFO 待ちもなかった。
- macOS の fmt、check、Clippy、Rust **62 件**（30+4+11+9+8）と Linux の Rust **61 件**（29+4+11+9+8）が合格。両 OS で debug / release ビルドと全 7 PTY、Linux では両版のスクリプトも合格。下記と同じローカルのイメージ・依存で通信を切って実行し、コンテナと試験領域の消失・Docker Desktop 停止を確認。変更は補完・入力説明とその試験だけで、画像の実画面確認は既測定を使用。起動については [回帰測定と前回の未達記録](interactive-performance.md) を区別した。

## 初回監査指摘の修正後（`aeb7770`、実装 `ec4c0b0`）

**修正版の起動は 183 回の中央値 4.237750 ms で、4 ms の目標を未達。** 以下の回帰試験は合格したが、修正前の 3.625083 ms は修正版の合格証拠には使わない。

1. `5d5b615`：[補完](../../src/completion.rs)で先頭が `-` のファイルには `./` を付加。[専用ボード試験](../../src/workspace/clipboard.rs)で `,clp` → `./--clipboard` を解析し、読み取り 0 回、ファイルの PNG と一致、直接指定のみ 1 回を確認。[隔離 PTY](../../tests/interactive_pty.py)でも保護された候補を確認してから Enter を送り、`cmp` で照合。`cat ,rf` は `-rf` の内容を出力し、`rm ,rf` は `./-rf` を表示後に取り消した。
2. `e0b934e`：説明するかの判定・警告・型診断でコマンドの末尾名を共用。`/bin/rm -rf victim` と `./rm -ri victim` に対する警告と確認指定を [live_pty](../../tests/live_pty.py) で照合。Enter を送らず、起動印なし・対象の内容と権限不変を確認。
3. `ec4c0b0`：`pin` 内の別名を記録と実行の前に一度だけ展開し、ランタイムと `flow` で `Mode::null_input` を共有。[results_pty](../../tests/results_pty.py) で `pin listing files`（`files` は `ls -a`）の `null → "ls" → pin [テキスト]` と固定結果、入力転送、式の `cat | wc -c`、`cat &` と回収を確認。
4. Linux 初回の `jobs_pty` は `interrupt_wait` で `released` を検出できず失敗。バックグラウンド出力が `wait` の入力中に届くと従来のヘルパーが捨てていたため、`aeb7770` で該当する待機入力に限り受信バイトを保持した。送信側の入力エコーは判定に含めない。失敗時の到着時刻は確認できていない。

macOS は下記 fmt、check、Clippy、Rust 61 件、両ビルド、PTY 7 本が通り、試験ヘルパー変更後は `jobs_pty` も再合格。Linux は下記の同一イメージ・ネットワーク遮断環境でローカル依存のみを使い再検証。Rust 60 件、全 7 PTY、両ビルドとスクリプト出力に合格し、`jobs_pty` は追加 2 回を含めて連続 3 回合格した。試験コンテナと一時領域の消失、Docker Desktop 停止を確認。画像の表示処理は変更しておらず、実端末は下記の既測定を参照する。

## macOS arm64

```sh
cargo fmt --all --check
cargo check --offline --all-targets
cargo clippy --offline --all-targets -- -D warnings
cargo test --offline
cargo build --offline --bins
for t in tests/*_pty.py; do python3 -B "$t" || exit 1; done
cargo build --offline --release --bins
```

すべて合格。Rust 61 件（本体 29、移行ツール 4、言語 11、移行比較 9、実行 8）。専用ペーストボードの子プロセス試験は二重計上していない。PTY は 7 本。以下は確認内容と証拠の対応。

| 対象 | 直接確認した内容 |
|---|---|
| [AppKit](../../src/workspace/clipboard/appkit.rs) | `otool -L` と `DYLD_PRINT_LIBRARIES`、専用ペーストボードでの明示操作時の PNG 取得。一般ペーストボードは使用していない |
| [補完](../../src/completion.rs)・[daily_pty](../../tests/daily_pty.py) | 上限、非ローカル境界の表記違い、リンク、実行権限、空白・記号の保護、既存の別名と設定、履歴候補。大量ファイル試験は別測定 |
| [live_pty](../../tests/live_pty.py) | 別名の `rm -i` と `-rf` の優先順位、再帰・転送・破棄の警告、JSON と gzip の診断、代替コマンドの起動なし、対象のモードと内容不変、FIFO 待ちなし |
| [interactive_pty](../../tests/interactive_pty.py) | Ctrl+R の次候補・不一致・取消・採用、あいまい補完、隔離 Git のブランチと変更・リポジトリ外・プロンプト、移動履歴と消失先、32 列の複数行と色・Unicode・取消、スクリプト出力との一致、reload の置換・失敗・復帰 |
| [jobs_pty](../../tests/jobs_pty.py)・[language_pty](../../tests/language_pty.py) | 端末制御・停止・再開・回収・割り込み、スクリプトと対話での同じ評価 |
| [results_pty](../../tests/results_pty.py) | `timeline` 順序・成否と短絡、`flow` の転送順・型不明、NUL と `wait`、JSON・CSV の表表示後に `cmp`、別プロセスへの復元と 0600・重複・上書き拒否。単体試験は表示外の不正データや破損・上限超過も検査 |
| [workspace_pty](../../tests/workspace_pty.py) | Kitty / iTerm2 / 通常の端末条件で画像命令と表示幅・30 列の代替表示、入力値エラー、元 PNG のバイト一致。実描画の証拠は下記 |
| [移行比較](../../tests/migration.rs) | `/bin/sh` および `/bin/zsh -f` で管理下の例だけを実行し、空・空白の引数、NUL を含む出力、両ストリーム、終了 1、転送と追記ファイルを rush と比較。変換時の非実行、3 行目の拒否と部分出力なしも確認 |

## 実端末の静止画

`d22c41f` の [check_views.py](../../tools/check_views.py) は既存の端末セッションを使わず、ランダムなタイトルの iTerm2 窓だけを撮影する。実行には macOS の画面収録・Apple Events の権限、iTerm2、Tesseract が必要。明示的に `cargo build --bin rush` の後、`python3 -B tools/check_views.py` を使う。各窓にローカルの試験画像 1 枚だけを許可し、許可の記憶はしない。

- 96×48 の桃色 PNG は 50% で 6,272 画素、125% で 39,200 画素。面積比 6.25。比較画面は桃・緑が各 25,088 画素、横位置の平均は左 116 / 右 340。これらの窓では寸法と `FINISHED` も OCR で確認した。
- 同じアプリで画像プロトコルを無効にした条件は桃 0 / 緑 2 画素、OCR で `PNG`、`text only`、`FINISHED` を確認。寸法の OCR は失敗したので、同じ試験窓の表示バッファから左右ラベルと `PNG 96x48` を別途確認した。別アプリや Kitty の実描画を主張しない。
- 初回は終了直後の一時ウィンドウが残ったため、識別子を照合して終了を確認し、短時間で終了したセッションの警告を避けるため表示保持時間を延長した。比較画像の出力待ちも事前確認の PTY を並行して読み取るよう修正した。画像 3 条件は一括実行時、代替表示は OCR と画面バッファの判定を分けた後に単独で合格。後者の変更後に全条件を一括では再実行していない。試験窓と専用の一時ディレクトリの消失を確認した。

## Linux の再検証（`f31b1fd`）

Linux 7.0.14-linuxkit aarch64、rustc 1.100.1、Git 2.39.5、Python 3.11.2。Docker Desktop にある公式 `rust:bookworm`（`sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d`）を利用した。今回の許可を得て不足していた `linux-raw-sys 0.12.1` だけを crates.io から一時取得し、手元のキャッシュからのコピーも含めて `Cargo.lock` の SHA-256 と照合した。

`Cargo.toml`、`Cargo.lock`、`src`、`tests` と一時依存キャッシュだけを読み取り専用で渡し、コンテナ内にコピーした。`--network none --pull=never --rm` と `CARGO_NET_OFFLINE=true` で次を実行した。

```sh
cargo build --locked --offline --bins
cargo test --locked --offline
for t in tests/*_pty.py; do timeout 45s python3 -B "$t" || exit 1; done
cargo build --release --bins --locked --offline
```

- Rust 60 件合格（本体 28、移行ツール 4、言語 11、移行比較 9、実行 8）。ペーストボード専用の macOS 試験は対象外。`/bin/zsh` がないため、移行比較内の zsh 実行部分は macOS の結果のみ。sh の実行比較と zsh の拒否診断は Linux でも検証した。
- 上表の全 7 本の PTY が合格。`let result = printf 'from linux' | cat`、`let text = result.text()`、`echo $text` の 3 行を保存して debug / release で実行し、いずれも出力は `from linux` と一致。Linux の GUI 描画試験ではない。
- コンテナの終了コード 0、一時 HOME を含む試験領域とコンテナの消失、実行中コンテナ 0 件を確認し Docker Desktop を停止した。
