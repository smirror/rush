# Issue #19 の検証

## 基準 79ac004（macOS arm64）

一時 HOME で同名の `fn echo` を定義。直接呼ぶと `local:two words`、捕捉すると外部 echo の `two words`。配列を1語に渡す場合と `< $r.stdout` は終了2、`--name=$label` はリテラル、失敗後に成功するループは終了0。

`cargo build --release --locked --offline --bins` 後に `python3 -B tools/bench_composition.py before`。対話の `cat 'a b' c d e | sort` を引数配列に対応する関数へ移すため、取得段を反復と追記、整列段をファイル入力に変更（2段書き換え）。同じ12行をソートして重複除去と件数に利用。新規ディレクトリごとにプロセス開始直前から最初の集計行 `a` まで15回、中央値115.4185 ms、IQR 11.2431 ms。外部段7起動、一時データファイル3個（spool と @file 2個）。各コマンドの起動を記録するラッパーは同じ PID で実プログラムに exec し、計測ログと入力はファイル数に含めない。全回 `a`、`b`、12を照合（wc の桁揃えを除く）。
