# rush

Rust 製の対話型 Unix シェル。普段はコマンドを書くだけ。繰り返しや分岐が必要になったら、試したパイプラインをそのまま `let` の右辺に置ける。

[ドキュメント一覧](docs/README.md) · [検証と配布](docs/distribution.md) · [ロードマップ](docs/roadmap.md)

## 起動する

Rust の stable ツールチェーンと Cargo を使い、リポジトリのルートから起動する。

```sh
cargo run
```

`rush 🙂 %> ` が表示されたら、以下を 1 行ずつ入力する。

```text
printf '%s\n' 'a b' c | sort | cat
let result = printf '%s\n' 'a b' c | sort | cat
if result.status == 0 {
    for item in result.lines() {
        printf '<%s>\n' $item
    }
}
```

最初の行はそのまま出力する。2 行目からは結果を保存し、`<a b>` と `<c>` を表示する。ブロックの途中では `... ` が次の行を待つ。同じ内容をファイルに保存して `cargo run -- example.rush` でも実行できる。

`exit` または空行で Ctrl+D を入力して終了する。対話履歴は `~/.rush_history` に保存する。入力を履歴に残したくないデータは直接貼り付けず、ファイル指定を使う。

## 試したコマンドを自動化する

[引数付きスクリプトの例](docs/automation.md)では `rush --check report.rush` で実行せず検査し、`rush report.rush 'June sales.json'` で入力を1回だけ取得して表と反復で使う。対話では Alt+L で入力を `let r =` に切り替え、確定後に `pin-from rows r.stdout` で再実行せず固定できる。[検証結果と性能比較](docs/reports/automation-verification.md)

[関数とパイプを組み合わせる](docs/composition.md)：配列引数 `...$files`、連結 `++`、関数の結果捕捉、バイト入力 `<<<`、失敗時に止める `try:`、逐次反復 `stream` の使い方。[変更前後の比較](docs/reports/composition-verification.md)

複数文の関数も捕捉でき、パイプの任意の段に置ける。`return 23` はその関数から終了コード23で戻る。バイナリの反復には `stream bytes0`、大きな出力の逐次処理には `stream chunks` を使う。[関数の終了状態とバイト列の例](docs/composition.md#関数からの復帰とパイプ接続)

## 日常の操作

`ls -la` と入力すると、隠しファイルを含む詳細表示であることを実行前に説明する。Ctrl+U で入力を消せる。`la` を使うには次を設定する。

```text
alias la='ls -la'
la src | grep rs
ls src/*.rs
```

次回も使う設定は `~/.rushrc` に 1 行ずつ書く。zsh の設定は自動では読み込まない。[日常の設定と操作](docs/daily.md)で PATH、環境変数、実在するファイルの Tab 補完、`suggest on`、`prompt` の例を確認できる。

## コマンドとジョブ

- 外部コマンド間の `|` はバイト列を逐次渡す。`<`、`>`、`>>`、`2>`、`2>>`、`2>&1` を指定できる。転送先は左から順に適用する。
- `&&` と `||` は同じ優先順位で左から判定する。パイプの終了コードは最終段のもの。実行しない側の変数や固定結果は展開しない。
- `sleep 10 &` のように単一パイプラインの末尾に `&` を付けるとバックグラウンドで起動する（標準入力は既定で `/dev/null`）。`jobs` で番号を調べ、`fg 1` で前面へ、Ctrl+Z で停止、`bg 1` で再開、`wait 1` で完了を待つ。前面のジョブの割り込みは Ctrl+C。関数やループの途中でも、割り込んだ入力の残りを実行せずプロンプトに戻る。対話中の `wait` で Ctrl+C を押すと待機だけを中断し、ジョブは残る。`jobs` で確認して再び `wait` できる。
- `rush slow.rush &` を `fg 1` で前面に戻すと、Ctrl+Z でスクリプトと同期実行中の子が一緒に止まる。再度 `fg 1` で再開し、Ctrl+C で中断できる。スクリプト内で明示的に `&` や `spawn` を使ったジョブは別グループで動く。
- `cd`、`jobs`、`fg`、`bg`、`wait`、`exit` などの組み込みは単独で使う。組み込み自体のリダイレクトやパイプ接続には対応しない。

## 機能別ガイド

| やりたいこと | 入口 |
|---|---|
| 入力中に作用や引数候補を見る | [説明と Tab 補完](docs/live.md)。`chmod 755 src` と入力し、**実行せず Ctrl+U で消す** |
| Ctrl+R で検索、`,sm` + Tab であいまい補完、Ctrl+J で複数行編集、Git 表示、履歴ジャンプ、設定再読込 | [対話の使い方](docs/interactive.md) |
| `timeline` と `flow` で実行結果を追う、`table` で JSON・CSV を見る、`session` で固定結果を保存・復元する、`view` で PNG を比較する | [結果の調査と再利用](docs/interactive.md) |
| コマンドを非同期実行する、JSON を読む | [関数・spawn・await・cancel・結果 API](docs/language.md) |
| 結果を `compare --side` で並べる、ファイルや macOS のクリップボードから PNG を入力する | [ワークスペース](docs/workspace.md) |
| 既存の sh・zsh スクリプトを移行する | [rush-migrate](docs/migration.md)。まず `cargo run --bin rush-migrate -- example.sh` で差分を確認 |

POSIX 互換モードはない。既存スクリプトは `sh script.sh` や `bash script.sh` で実行する。未引用の引数で `*` と `?` を展開する。一致しない場合はエラー。`**` と `;` での文の連結は未対応。未引用の `$name` は 1 語全体の場合だけ展開し、`"$name"` は文字列として渡す。

## 開発

[両 OS の検査と配布手順](docs/distribution.md) · [macOS の起動時間と 4 ms の判定](docs/reports/startup-measurements.md) · [実装と配布の検証結果](docs/reports/release-verification.md)

ロック済み依存を準備して `python3 -B tools/regression.py` を実行すると、Cargo 検査、ビルド、集計結果照合、全 PTY 試験を順に行う。

[設計方針](docs/design.md) · [検証記録と性能比較](docs/reports/README.md) · [初期実装の参考](https://github.com/ytakano/rust_zero)

```sh
cargo fmt --all --check
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --bins
```

実際の入力編集やジョブ制御の確認には、ビルド後に macOS の通常のシェルから `for f in tests/*_pty.py; do python3 -B "$f" || break; done` を実行する。Python 3 の標準ライブラリを使う。ジョブ制御のテストでは、親シェルとして `/bin/bash` も起動する。
