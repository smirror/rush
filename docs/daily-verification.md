# Phase 5〜7 の検証記録

変更前は `08cd6d6`。以下の macOS の一括検証は `8fa4801`、arm64、rustc 1.99.1。ビルドと実行の確認を分けた。ユーザーの `~/.rushrc` とログインシェルは変更していない。

## macOS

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
| [daily_pty.py](../tests/daily_pty.py) | 隔離 HOME の設定エラーと再起動、別名、子の環境と PATH、空白や演算子を含む補完、glob と診断、履歴候補・取消・設定解除、成功と失敗の表示 |
| [jobs_pty.py](../tests/jobs_pty.py) | 前面起動と端末入力、停止・再開・中断、回収、非同期 FIFO、親シェルの端末所有、スクリプトの子の制御 |
| [language_pty.py](../tests/language_pty.py) | スクリプトと対話で同じパイプライン・制御構文、割り込み時の後続処理抑止 |
| [live_pty.py](../tests/live_pty.py) | `ls -la`、別名、作用と型注意、入力中は代替コマンド非起動・対象変更なし・FIFO 待ちなし |
| [workspace_pty.py](../tests/workspace_pty.py) | 160 列の左右表示、30 列の縦表示、元バイト列の再利用、Kitty / iTerm2 / 非対応の出力 |
| [migration.rs](../tests/migration.rs) | 管理下の例だけを sh と rush で比較。3 ファイル、引数、両出力、終了コード、未対応構文での拒否と変換時非実行 |

[実端末の画素と専用ペーストボードの確認](workspace.md) は PTY とは別の試験。iTerm2 の確認ダイアログではテスト画像 1 枚だけを許可し、選択の記憶は無効のまま。実端末の試験用一時ディレクトリの残数は 0。再試行での OCR の不安定さと終了処理の制約も同ページに記録した。

## Linux（準備確認のみ）

ローカルの Docker Desktop で `python:3.12-slim-trixie`（`5e2bdb1b0d54`）を `--pull=never --network none --rm` で起動した。Linux 7.0.14-linuxkit aarch64、Python 3.12.16、Bash 5.2.37。`os.openpty()` で `/dev/pts/0` を取得。対話 Bash の出力に貼り付けモードの制御列が付くことを再現し、`tests/jobs_pty.py` の親シェル側で取り除いた。修正後に PID と終了コードを正しく取得できた。

ローカルイメージに Linux の `rustc` と Cargo がなく、ホストのオフラインキャッシュにも `linux-raw-sys 0.12.1` がない。**Linux 上で rush 自体はまだビルド・実行していない。** 試験コンテナの終了後に実行中 0 件を確認し、Docker Desktop を停止した。Rust・Python・Bash のある Linux 環境と依存パッケージを利用できたら、ビルド、Rust テスト、各 PTY テストとスクリプトの実行を確認する。
