# 対話シェルの性能測定

## 基準値（`3cd8eef`）

同じ Mac で各シェルを 15 回ずつ起動した。表は各区間の中央値（ミリ秒）。この版の rush にはプレビュー機能がないため、`RUSH_NO_PREVIEW` は未設定とした。

| シェル | 起動 → プロンプト | 1 文字の入力応答 | Enter → 外部コマンドの出力 |
|---|---:|---:|---:|
| rush（release） | 3.4573 | 0.0141 | 0.9740 |
| `/bin/bash --noprofile --norc -i` | 4.6434 | 0.0122 | 1.9168 |

測定環境は Apple M4 Pro（arm64）、macOS 27.3.1、Python 3.15.3、Bash 3.2.57、rustc / Cargo 1.99.1。`git archive 3cd8eef` を Python の `TemporaryDirectory` に展開し、作業ツリーとは別の `HOME`、`CARGO_HOME`、`TMPDIR` で `cargo build --release --offline` を実行した。Cargo のレジストリ索引とキャッシュはコピーして使用した。この版は `Cargo.lock` を追跡していないため、依存関係の解決結果は環境により変わり得る。測定時は rustyline 14.0.0、nix 0.28.0、dirs 5.0.1、signal-hook 0.3.18 を使用した。

## 再測定

macOS でリポジトリのルートから実行する。[測定スクリプト](../tools/bench.py)は Python 3 の標準ライブラリだけを使う。

```sh
cargo build --release
env -u RUSH_NO_PREVIEW python3 tools/bench.py target/release/rush
RUSH_NO_PREVIEW=1 python3 tools/bench.py target/release/rush
```

各実行で rush と Bash の両方を測る。`RUSH_NO_PREVIEW=1` は rush にだけ渡す。バイナリのパスを省略すると `target/release/rush` を使う。回数は `-n 15` のように指定できる。各シェルを 1 回ずつ予備実行して除外し、以降は 1 組ごとに起動順を入れ替える。

## 測定区間と限界

毎回、新しい疑似端末（PTY、80 列 × 24 行）を制御端末にし、空の一時ディレクトリを `HOME`、`TMPDIR`、作業ディレクトリに使う。両者とも `TERM=xterm-256color`、`LANG=en_US.UTF-8`、`PATH=/usr/bin:/bin` とし、プロンプトを `rush 🙂 %> ` に揃える。macOS の Bash の移行案内は抑止する。端末のカーソル位置の問い合わせには 1 行 1 列と応答する。

1. **起動**：`os.forkpty()` の直前から、親が最初のプロンプトの末尾まで読み取るまで。PTY の作成と子プロセスの初期設定も含む。
2. **入力応答**：端末の自動エコーが無効であることを確認し、先頭の `/` を送ってから、行エディタが出力した `/` を読み取るまで。
3. **外部コマンド起動**：`/bin/echo 'RUSH_'OKZ` の末尾の `Z` が表示されるのを待つ。Enter の送信直前から出力行 `RUSH_OKZ` の改行を読み取るまでを測る。絶対パスで組み込みを避け、引用符で入力表示と出力を区別する。次のプロンプトと `exit` による正常終了も確認するが、時間には含めない。

これは親が PTY 越しに観測した経過時間で、画面描画や `exec` 単体の時間ではない。入力応答は最初の 1 文字だけで、長い行の編集やプレビューの計算完了は測らない。OS のキャッシュは消去せず、スケジューリングや他の処理の影響も受ける。特に微小な差は同じ環境で再測定して判断する。
