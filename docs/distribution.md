# 検証とローカル配布物の作成

[ドキュメント一覧](README.md) · [検証記録](reports/README.md) · [ロードマップ](roadmap.md)

対象は Unix の macOS / Linux。ビルドしたOS・CPU向けのネイティブバイナリであり、他のCPUや古いOS・libcとの互換性は保証しない。Linux の配布物は glibc 環境向け。署名・公証・自動更新は含まない。シェルの変更や設定の移行は不要。

対話エディタには Rustyline 14.0.0 の同梱ソースを使う（リポジトリ内 `vendor/rustyline/RUSH.md`）。端末から既に受け取った連続入力の再描画をまとめるためで、ビルド時に外部のソースを上書きしない。配布物の `LICENSE.rustyline` は同ライブラリの MIT 許諾文で、展開後に原文との一致も検査する。

## 検査

Rust stable（rustfmt、Clippy）、Python 3.11 以降、Git、Bash、一般的な Unix コマンド、PTY が必要。Linux では PID 1 が孤児を回収する環境を使う。リポジトリのルートから実行し、`CARGO_TARGET_DIR` や `RUSH_NO_PREVIEW` は指定しない。

```sh
cargo fetch --locked --target "$(rustc -vV | awk '/^host:/{print $2}')"
python3 -B tools/regression.py
```

`Cargo.lock` の依存を準備した後はオフライン。整形、全ターゲットの check と Clippy（警告はエラー）、Rust 試験、debug/release 両方の集計例で引数・入力・出力をバイト照合し、debug で `tests/*_pty.py` を実行する。失敗したコマンドで中止する。`tools/check_composition.py` は履歴 `79ac004` がある作業コピーで当時の実行ファイルとも比較する別検査。GitHub の `Rust` ワークフローは対象ファイルの main への push / PR 時に両 OS で検査し、リポジトリには書き込まない。結果は Actions の各 OS のログを参照し、失敗時は同じ版で再現して修正する。

## 起動速度の測定

macOS 実機で測定する。共有 CI の合否には使わない。回帰検査と一緒に測る場合は `tools/regression.py` に `--startup` を加える。個々の測定値も残す場合は、release ビルドを終え、他のビルドが動いていない状態で次を実行する。

```sh
mkdir -p target/benchmarks
env -u RUSH_NO_PREVIEW python3 -B tools/bench_gate.py \
  --raw "target/benchmarks/startup-$(date +%Y%m%d-%H%M%S).tsv"
```

[判定条件と基準値](reports/release-verification.md)に従い、結果の要約は Markdown に記録する。生データはローカルで保管し、Git や配布物に含めない。同名のファイルがある場合は上書きせずに停止する。

## 配布物

クリーンなコミットを使い、両 OS でそれぞれ実行する。`target/dist/` に同名の配布物があれば上書きせず失敗する。

```sh
python3 -B tools/package.py
cd target/dist
shasum -a 256 -c rush-*.tar.gz.sha256
```

`rush-<コミット先頭12桁>-<OS>-<CPU>.tar.gz` と対応する `.sha256` ができる。アーカイブには `bin/rush`、`bin/rush-migrate`、`BUILD.txt`（完全なコミットIDとRustの情報）、ライセンス、説明書を収録。作成時に別の一時領域へ展開し、両バイナリのハッシュ、集計例、移行後のスクリプト、関数パイプを確認する。チェックサムで破損は検出できるが、配布元の認証はできない。

入手後は信頼できる経路で得たチェックサムと照合してから新しいディレクトリで `tar -xzf <アーカイブ>`。展開先の `bin/rush --check example.rush` で構文だけ確認し、実行するなら `bin/rush example.rush` と指定する。対話で試す場合は `HOME` と `TMPDIR` に空の試験用ディレクトリを指定すれば、普段の `.rushrc` や履歴を使わない。配布物はリポジトリやパッケージレジストリへ自動公開しない。

## macOS からローカル Linux コンテナで検査する場合

起動済みのローカル Docker と信頼できる既存 Rust イメージ、ホスト側に Cargo の標準 sparse index と Linux 向けロック済み依存がある場合の補助手順。イメージは Python 3.11 以降を含むものを使う。

```sh
python3 -B tools/linux_regression.py --image rust:bookworm --package
```

`--package` を省くと試験のみ。最小イメージに rustfmt / Clippy がない場合に限り `--without-lints` を指定し、省略した項目は macOS 側で検査する。コミット済みのソースとチェックサムを検査した依存だけを一時領域にコピーする。コンテナは `--init`、通信なし、2 CPU 上限。終了時に試験用コンテナと一時コピーを片付け、配布物だけを `target/dist/` へ戻す。Docker 自体の起動・停止は行わない。
