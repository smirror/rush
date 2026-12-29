# Phase 5〜7 の検証記録

[検証記録一覧](README.md) · [対話性能](daily-performance.md) · [普段の設定と操作](../daily.md)

変更前は `08cd6d6`。以下の macOS の一括検証は `8fa4801`、arm64、rustc 1.99.1。ビルドと実行の確認を分けた。ユーザーの `~/.rushrc` とログインシェルは変更していない。

## 削除プレビュー修正後の最終検証（`36c169c`）

監査で見つかった問題には、判断に必要な情報を落としていたという共通点があった。画像入力では引数の出所、補完ではマウントの別表記、削除の説明では別名を含むオプションの順序をそれぞれの処理で確認するようにした。

- 修正前、`rm -i -rf target` の予測が「再帰削除（確認指定）」となり、新しい試験が失敗した。修正後は `Stage::removal` が左から順に評価する。[単体試験](../../src/live.rs) `rm_confirmation_follows_expanded_option_order` で順序の反転、結合、同じ指定の繰り返し、長いオプション、別名、未知の値、`--` の境界を含む 16 例が合格。
- [対話試験](../../tests/live_pty.py)は隔離した `~/.rushrc` に `alias rm='rm -i'` と `alias remove='rm -rf'` を設定した。`rm -rf` と `rm -i -rf` は確認なし、`rm -rf -i` と `remove -i` は確認指定、未知の指定は不明となった。転送や次のパイプ段の説明も照合。Enter は送らず、PATH 上の代替コマンドの起動印なし、転送先の作成なし、対象の内容とモードに変化なし。
- macOS で fmt、check、Clippy 合格。Rust は macOS **52 件**（22+4+11+7+8）、Linux **51 件**（21+4+11+7+8）。両 OS で debug / release ビルドと全 5 本の PTY、Linux で両版のスクリプトに合格。Linux の環境・隔離方法は下記と同じ。一時領域・コンテナの消失と Docker Desktop 停止を確認。性能は [修正後の再測定](daily-performance.md)、実端末の画素は [既測定の結果](../workspace.md) を参照。

## 画像入力・補完の修正後の再検証（`2ad40c2`）

- `2a826de`：[パーサー](../../src/parser.rs)で展開前の `image NAME --clipboard` を識別する。別名を適用する場合はこの印を消す。[専用ペーストボードの試験](../../src/workspace/clipboard.rs) `only_explicit_clipboard_flag_reads` は、子プロセスの一時ディレクトリに `--clipboard` という PNG ファイルだけを用意する。`image test *`、`--clip*`、引用、変数、固定値、別名では同じ引数列でも読み取り関数の呼び出しが合計 0 回、明示指定で初めて 1 回になることを確認した。macOS では専用の `NSPasteboard`、Linux では代替関数で検査した。
- `2ad40c2`：[補完の回帰試験](../../src/completion.rs) `nonlocal_boundaries_are_deny_first` では模擬マウント表で `/Volumes/Share` の大文字・小文字違い、配下のローカル指定、Unicode の表記違いを拒否。`differently_cased_mount_and_symlink_do_not_enumerate` では実在する一時ディレクトリとリンクの両方で探索件数 0、拒否指定を外すと候補が出ることを確認した。実際の共有サーバーには接続していない。
- 下記と同じ検証手順で macOS は fmt、check、Clippy、Rust **51 件**（21+4+11+7+8）、Linux は Rust **50 件**（20+4+11+7+8）が合格。両 OS で debug / release ビルド、PTY 5 本、Linux で両版のスクリプトも合格。子プロセス内で同じテストを 1 件実行する分は二重計上していない。[最終の性能測定](daily-performance.md)は別途実施。実端末の画素は下記の測定を参照し、今回は再測定していない。
- Linux の初回取得前に Docker Hub 公式 `rust:bookworm` と crates.io の不足依存を対象に許可を得た。再検証はローカルの同一イメージと再取得した `linux-raw-sys 0.12.1` を用い、アーカイブの検証後にネットワークなしで実施。一時領域と試験コンテナの消失、Docker Desktop の停止を確認した。

## macOS（初回）

```sh
cargo fmt --all --check
cargo check --offline --all-targets
cargo clippy --offline --all-targets -- -D warnings
cargo test --offline
cargo build --offline --bins
for t in tests/*_pty.py; do python3 -B "$t" || exit 1; done
cargo build --release --offline --bins
```

上記はすべて成功。Rust は本体 18、移行ツール 4、言語 11、移行比較 7、実行 8 の計 48 件。性能は [15 回の中央値と四分位範囲](daily-performance.md) を参照。外部コマンドの出力までの時間と長い行の編集の中央値は短くなったが、起動は遅くなった。

| 試験 | 直接確認した内容 |
|---|---|
| [daily_pty.py](../../tests/daily_pty.py) | 隔離 HOME の設定エラーと再起動、別名、子の環境と PATH、空白や演算子を含む補完、glob と診断、履歴候補・取消・設定解除、成功と失敗の表示 |
| [jobs_pty.py](../../tests/jobs_pty.py) | 前面起動と端末入力、停止・再開・中断、回収、非同期 FIFO、親シェルの端末所有、スクリプトの子の制御 |
| [language_pty.py](../../tests/language_pty.py) | スクリプトと対話で同じパイプライン・制御構文、割り込み時の後続処理抑止 |
| [live_pty.py](../../tests/live_pty.py) | `ls -la`、別名、作用と型注意、入力中は代替コマンド非起動・対象変更なし・FIFO 待ちなし |
| [workspace_pty.py](../../tests/workspace_pty.py) | 160 列の左右表示、30 列の縦表示、元バイト列の再利用、Kitty / iTerm2 / 非対応の出力 |
| [migration.rs](../../tests/migration.rs) | 管理下の例だけを sh と rush で比較。3 ファイル、引数、両出力、終了コード、未対応構文での拒否と変換時非実行 |

[実端末の画素と専用ペーストボードの確認](../workspace.md) は PTY とは別の試験。iTerm2 の確認ダイアログではテスト画像 1 枚だけを許可し、選択の記憶は無効のまま。実端末の試験用一時ディレクトリの残数は 0。再試行での OCR の不安定さと終了処理の制約も同ページに記録した。

## Linux（aarch64、`d985351`）

ローカルの Docker Desktop で `python:3.12-slim-trixie`（`5e2bdb1b0d54`）を `--pull=never --network none --rm` で起動した。Linux 7.0.14-linuxkit aarch64、Python 3.12.16、Bash 5.2.37。`os.openpty()` で `/dev/pts/0` を取得。対話 Bash の出力に貼り付けモードの制御列が付くことを再現し、`tests/jobs_pty.py` の親シェル側で取り除いた。修正後に PID と終了コードを正しく取得できた。

その後、公式 `rust:bookworm`（取得時の digest `sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d`）と不足していた `linux-raw-sys 0.12.1` を取得。依存アーカイブは手元の `Cargo.lock` と SHA-256 を照合した。ビルドとテストは Linux 7.0.14-linuxkit aarch64、rustc / Cargo 1.100.1、Python 3.11.2。`Cargo.toml`、`Cargo.lock`、`src`、`tests` と必要な Cargo キャッシュだけを一時領域から読み取り専用で渡し、`--network none --pull=never --rm` のコンテナ内にコピーして実行した。

```sh
cargo build --locked --offline --bins
cargo test --locked --offline -q
for t in tests/*_pty.py; do timeout 40s python3 -B "$t" || exit 1; done
cargo build --release --bins --locked --offline
```

- debug / release ビルド成功。Rust テストは本体 17、移行ツール 4、言語 11、移行比較 7、実行 8 の計 **47 件合格、失敗・無視 0 件**。macOS 専用のペーストボード試験は Linux ではコンパイル対象外。
- 上記 PTY 5 本がすべて合格。Bash の端末所有、子プロセスの停止・再開・割り込みと回収、補完、履歴候補、プレビュー、画像表示命令と非対応時の出力を検証した。Linux の端末エミュレーターの画素は測定していない。
- `let result = printf 'from linux' | cat`、`let text = result.text()`、`echo $text` の 3 行を保存して debug / release の `rush` で実行し、いずれも `from linux` と一致した。
- 2 回の試験後に各一時ディレクトリとコンテナの消失を確認し、実行中のコンテナが 0 件の状態で Docker Desktop を停止した。
