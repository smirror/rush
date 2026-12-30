# テストと配布用アーカイブの作成

[English](en/distribution.md) · [ドキュメント一覧](README.md) · [ロードマップ](roadmap.md)

macOS と Linux で、ソースからテストを実行し、その環境用のアーカイブを作成する手順です。ログインシェルや普段の設定を変更する必要はありません。

## テストを実行する

安定版の Rust（rustfmt、Clippy を含む）、Python 3.11 以降、Git、Bash、一般的な Unix コマンド、疑似端末（PTY）が必要です。Linux では、親を失ったプロセスを PID 1 が回収する環境を使います。

リポジトリのルートで実行します。`CARGO_TARGET_DIR` と `RUSH_NO_PREVIEW` は指定しないでください。

```sh
cargo fetch --locked --target "$(rustc -vV | awk '/^host:/{print $2}')"
python3 -B tools/regression.py
```

1 行目で `Cargo.lock` に記録された依存パッケージを取得します。2 行目はオフラインで次の検査を行い、失敗した時点で停止します。

1. rustfmt、全ターゲットの `cargo check`、Clippy、Rust のテストを実行します。Clippy の警告はエラーとして扱います。
2. debug 版と release 版で、同じ集計処理を新旧の書き方で実行し、引数・入力・出力をバイト単位で比較します。
3. debug 版で `tests/*_pty.py` を実行し、キー入力、画面の再描画、ジョブ制御などを確認します。

過去のコミット `79ac004` が手元にあれば、`python3 -B tools/check_composition.py` で当時の実行ファイルとも比較できます。これは通常のテストとは別の検査です。

## 起動速度の測定

macOS の実機で、release ビルドが終わってから測定します。他のビルドやテストを同時に走らせないでください。共有 CI の合否には使いません。

```sh
cargo build --release --bins --locked --offline -j 2
mkdir -p target/benchmarks
env -u RUSH_NO_PREVIEW python3 -B tools/bench_gate.py \
  --raw "target/benchmarks/startup-$(date +%Y%m%d-%H%M%S).tsv"
```

毎回、新しい PTY と空のホームディレクトリを用意し、プロセスの作成直前から最初のプロンプトを受け取るまでを測ります。rush と Bash の起動順を交互に入れ替え、各セットでそれぞれ 1 回ずつ予熱します。

**61 回ずつ 3 セットの中央値と、全 183 回の中央値がすべて 4 ms 以下なら合格です。** 全体が 4 ms 以下でも、1 セットでも超えれば未達です。Bash は比較用で、合否には使いません。回帰試験の後に続けて判定するには、`python3 -B tools/regression.py --startup` を使います。

試行ごとの値は、未達の回も含めて `target/benchmarks/` に保管します。同名のファイルは上書きできません。生データは Git や配布物に含めず、結果を共有するときは、対象の版、測定環境、各セットの中央値、全体の中央値とばらつきを添えてください。

## 配布用アーカイブを作る

変更をコミットしてから、対象の OS と CPU ごとに次のコマンドを実行します。Linux 版は glibc 用です。別の CPU、古い OS や libc での動作は保証していません。

```sh
python3 -B tools/package.py
cd target/dist
shasum -a 256 -c rush-*.tar.gz.sha256
```

`rush-<コミットの先頭12桁>-<OS>-<CPU>.tar.gz` と、対応する `.sha256` ができます。どちらかがすでにあれば停止します。アーカイブには次のファイルが入ります。

- `bin/rush`、`bin/rush-migrate`
- コミット ID と Rust の情報を記載した `BUILD.txt`
- 日本語と英語のガイド、ライセンス、同梱した Rustyline 14.0.0 の許諾文 `LICENSE.rustyline`

作成時に一時ディレクトリへ展開し、両バイナリのハッシュ、集計例、移行後のスクリプト、関数を含むパイプを検査します。署名、公証、自動更新、外部への公開は行いません。

受け取った側では、信頼できる経路で入手したチェックサムと照合し、空のディレクトリに展開してください。チェックサムだけでは配布元を確認できません。展開したディレクトリで `bin/rush --check example.rush` を実行すると、スクリプトの構文だけを検査できます。実行するには `bin/rush example.rush` を使います。

## macOS から Linux 版を検査する

起動済みの Docker、信頼できるローカルの Rust イメージ（Python 3.11 以降を含む）、ホスト側の Cargo の標準 sparse インデックスと Linux 向けの依存パッケージが必要です。リポジトリのルートで実行します。

```sh
python3 -B tools/linux_regression.py --image rust:bookworm --package
```

`--package` を省くとテストだけを実行します。イメージに rustfmt と Clippy がない場合だけ `--without-lints` を指定し、その 2 項目は macOS で検査してください。

コミット済みのソースと、チェックサムを照合した依存パッケージを一時領域にコピーします。コンテナは `--init` を使い、通信を遮断し、CPU を 2 個までに制限します。終了時にコンテナと一時コピーを片付け、配布物だけを `target/dist/` に戻します。Docker 自体の起動や停止は行いません。
