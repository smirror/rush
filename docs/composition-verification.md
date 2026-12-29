# Issue #19 の検証

## 集計の比較（macOS arm64）

実装の比較範囲は `79ac004..5ba5484`。コマンド全体は [計測スクリプト](../tools/bench_composition.py) の `OLD` と `NEW`、実行例は[使い方](composition.md)を参照。対話で試すファイル名を配列にする箇所を除き、パイプ本体のどの段を関数化のために書き換えたかを数えた。

| 同じ4ファイル、12行 | 変更前 | 変更後 |
|---|---:|---:|
| パイプ本文の書き換え | 2段 | 0段 |
| 外部段の起動数 | 7 | 4 |
| 一時データファイル | 3 | 0 |
| 初回結果までの中央値、各15回 | 115.4185 ms | 58.5433 ms |
| 四分位範囲（inclusive） | 11.2431 ms | 7.0339 ms |

変更後は `python3 -B tools/bench_composition.py after`。対話の `cat ...$files | sort` をそのまま関数の本体に置き、取得1回、`uniq`、`wc -l` 各1回。全回4起動・0ファイル。ローカルでの計測用ラッパー込みの所要時間であり、シェル単体の起動時間でも一般的な高速化の保証でもない。

時間とは別に、`cargo build --bins --locked --offline` 後に `python3 -B tools/check_composition.py` で旧版を一時領域に再ビルドし、現行版とバイト照合。旧版と同じ依存を解決できるローカルの Cargo.lock を両方に使う。旧版のファイルパスはプローブで読み、双方とも同じ stdin 条件で実ツールに渡した。`cat` が受けたファイル名は順に `a b`、`c`、`d`、`e`（NUL 付き計10 B）。両消費側の入力はそれぞれ24 B（`a` 8行、`b` 4行）、出力は4 B と9 B（空白6個＋`12`＋LF）。メタデータを除く全5列が空白・末尾 LF を含めて一致した。旧版ではファイル名列が4回の呼び出しに分かれていた。

## 基準 79ac004（macOS arm64）

一時 HOME で同名の `fn echo` を定義。直接呼ぶと `local:two words`、捕捉すると外部 echo の `two words`。配列を1語に渡す場合と `< $r.stdout` は終了2、`--name=$label` はリテラル、失敗後に成功するループは終了0。

`cargo build --release --locked --offline --bins` 後に `python3 -B tools/bench_composition.py before`。対話の `cat 'a b' c d e | sort` を引数配列に対応する関数へ移すため、取得段を反復と追記、整列段をファイル入力に変更（2段書き換え）。同じ12行をソートして重複除去と件数に利用。新規ディレクトリごとにプロセス開始直前から最初の集計行 `a` まで15回、中央値115.4185 ms、IQR 11.2431 ms。外部段7起動、一時データファイル3個（spool と @file 2個）。各コマンドの起動を記録するラッパーは同じ PID で実プログラムに exec し、計測ログと入力はファイル数に含めない。全回 `a`、`b`、12を照合（wc の桁揃えを除く）。

## 実装別の確認

[tests/composition_pty.py](../tests/composition_pty.py) を `python3 -B` で実行。失敗例は終了コードだけでなく、誤ったコマンドの起動印や、後続の書き込みがないことも検査している。

| 変更 | 試験 | 確認した内容 |
|---|---|---|
| `3f5785a` 解決と捕捉 | dispatch | `echo` の本文一致。対話で別名、同名関数、明示パスの説明と実行先を確認。関数内の起動2回、パス1回。未対応6例では外部の起動なし。 |
| `616b412` バイト入力 | byte_input | 全256値×4096＋LF、stderr、空入力、再利用、固定名、競合5例、早期終了、Ctrl+C、PID 消失。FD 上限48で64回短く読み捨てても完走。 |
| `8c91a8d` 展開 | spread | argv と paths0、固定引数の間に空・改行・記号等9要素。空配列、型、転送先、4 MB 引数（E2BIG）を拒否。 |
| `2a316cd` 連結 | compose | オプションとパスの空白・改行を保持。引用・語の一部は従来通り。演算子を再評価せず、不正6例は後続未実行。 |
| `89d617e` 失敗 | failure | 終了37を関数、条件、反復から伝播、JSON 変換失敗2と区別。短絡、`yes \| head`、次の対話入力も確認。 |
| `caffcf1` 逐次入力 | stream | 1件目への応答がないと2件目を送らない試験、UTF-8 分割、CRLF、未終端、NUL、1 MiB 超・不正 UTF-8、送信側終了23、try と Ctrl+C で回収。 |
| `5ba5484` 統合 | workflow | 対話→関数捕捉→スクリプトで同じ引数列3組、同じ集計。未確定の stream の表示で作用と項目上限を確認。 |

## 回帰と片付け

- macOS arm64：`cargo fmt --all --check`、`cargo check --locked --offline --all-targets`、`cargo clippy --locked --offline --all-targets -- -D warnings`、`cargo test --locked --offline`（35+4+7+13+9+8 = 76件、子プロセス内の再実行は加算せず）合格。ガイドの6例を debug/release で `--check` と実行（git の一覧は固定出力で代替）。
- Linux 7.0.14-linuxkit aarch64：Docker `rust:bookworm`（sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d、rustc 1.100.1）。必要なソースとローカルのロック済み依存だけを一時領域に準備し、ネットワークなしで Cargo テスト75件（34+4+7+13+9+8）合格。debug/release とも集計例の `--check` と実行に合格。実機 Linux ではなくコンテナ内の結果。
- 両環境で debug/release の `cargo build --bins --locked --offline` と debug の `tests/*_pty.py` 全9本（automation, composition, daily, interactive, jobs, language, live, results, workspace）合格。逐次入力1/16 MiB 時の `wait4` 最大 RSS は macOS 4064/4064 KiB、Linux 17216/17216 KiB。起動元などの影響を含む指標で、絶対値は OS 間で比較しない。1項目とパイプで処理し、総量分のバッファは作らない。
- 試験調整時、送信元ではなく本文の `echo` が表示した直後に Ctrl+C を送ると、前景切替中でプロンプト復帰を確認できない回があった。最終試験では送信元自身が stderr に待機印を出し、入力待ち中の割り込みと PID 消失を検査した。任意の切替瞬間のシグナル競合を網羅する試験ではない。
- 旧版の再ビルド、計測、ガイド、PTY は試験専用の一時領域を使用。Linux 用コピーの消失、コンテナ残数0、Docker Desktop の停止を確認。リポジトリの通常の Cargo ビルド出力と既存の `.pi/` は維持。実設定への反映、push、公開、Issue 更新は行っていない。
