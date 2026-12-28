# Phase 8〜10 の検証記録

変更前 `00233d7`、実装 `d7c109c`。これは [Phase 5〜7 の結果](daily-verification.md) とは別の検証である。`f31b1fd`（実装・試験は `d7c109c` と同じ）で Linux の実行を確認した。macOS の既定起動は初回 61 回で 4.1990 ms、追加確認では 3 セット各 61 回とも中央値が 4 ms 以下だった。 [操作ガイド](interactive.md)と[測定条件・結果](interactive-performance.md)を参照。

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
| [AppKit](../src/workspace/clipboard/appkit.rs) | `otool -L` と `DYLD_PRINT_LIBRARIES`、専用ペーストボードでの明示操作時の PNG 取得。一般ペーストボードは使用していない |
| [補完](../src/completion.rs)・[daily_pty](../tests/daily_pty.py) | 上限、非ローカル境界の表記違い、リンク、実行権限、空白・記号の保護、既存の別名と設定、履歴候補。大量ファイル試験は別測定 |
| [live_pty](../tests/live_pty.py) | 別名の `rm -i` と `-rf` の優先順位、再帰・転送・破棄の警告、JSON と gzip の診断、代替コマンドの起動なし、対象のモードと内容不変、FIFO 待ちなし |
| [interactive_pty](../tests/interactive_pty.py) | Ctrl+R の次候補・不一致・取消・採用、あいまい補完、隔離 Git のブランチと変更・リポジトリ外・プロンプト、移動履歴と消失先、32 列の複数行と色・Unicode・取消、スクリプト出力との一致、reload の置換・失敗・復帰 |
| [jobs_pty](../tests/jobs_pty.py)・[language_pty](../tests/language_pty.py) | 端末制御・停止・再開・回収・割り込み、スクリプトと対話での同じ評価 |
| [results_pty](../tests/results_pty.py) | `timeline` 順序・成否と短絡、`flow` の転送順・型不明、NUL と `wait`、JSON・CSV の表表示後に `cmp`、別プロセスへの復元と 0600・重複・上書き拒否。単体試験は表示外の不正データや破損・上限超過も検査 |
| [workspace_pty](../tests/workspace_pty.py) | Kitty / iTerm2 / 通常の端末条件で画像命令と表示幅・30 列の代替表示、入力値エラー、元 PNG のバイト一致。実描画の証拠は下記 |
| [移行比較](../tests/migration.rs) | `/bin/sh` および `/bin/zsh -f` で管理下の例だけを実行し、空・空白の引数、NUL を含む出力、両ストリーム、終了 1、転送と追記ファイルを rush と比較。変換時の非実行、3 行目の拒否と部分出力なしも確認 |

## 実端末の静止画

`d22c41f` の [check_views.py](../tools/check_views.py) は既存の端末セッションを使わず、ランダムなタイトルの iTerm2 窓だけを撮影する。実行には macOS の画面収録・Apple Events の権限、iTerm2、Tesseract が必要。明示的に `cargo build --bin rush` の後、`python3 -B tools/check_views.py` を使う。各窓にローカルの試験画像 1 枚だけを許可し、許可の記憶はしない。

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
