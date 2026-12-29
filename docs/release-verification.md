# 実装・配布検証ノート

## 比較基準

- macOS arm64、Rust 1.99.1。作業開始時の `origin/main` と `git ls-remote origin refs/heads/main` は `8a57ff449cc76567bbd297f32caeea4bfd1fc0e0`。手元の `main` は `5d39f7d7e4465a8064be02bde6b72b562179346b`。先行50コミットの合計は28ファイル、+3611/−232行。Issue #18、#19 の実装・テスト・ガイド・計測ツール。既存未追跡 `.pi/` は含めない。
- 基準版の仕様は [automation](automation.md) と [composition](composition.md)。関数の捕捉は単一外部パイプラインのみ、関数のパイプ接続と明示 return は未対応。捕捉は各8 MiB、反復は UTF-8 かつ1項目1 MiB。`python3 -B tools/bench_composition.py after` 15回で初回集計行の中央値50.3059 ms、IQR 3.1768 ms、外部4段、一時データ0個。起動単体の判定とは別。

## 起動測定条件

`cargo build --release --bins --locked --offline`、`env -u RUSH_NO_PREVIEW python3 -B tools/bench_gate.py --baseline --raw docs/baseline-5d39f7d.tsv`。最終判定は `--baseline` を外し新しい記録先を使う。`tools/bench.py` の `trial` を変更せず、毎回空の一時HOME、80×24の新規PTY。`forkpty` 直前から最初のプロンプトを親が受信するまで。カーネルエコー無効も確認。既定の rush と `/bin/bash --noprofile --norc -i` を交互に先行させ、各セットで各シェル1回ずつウォームアップ後61回を採用、3セット。全セットと合計183回の起動中央値すべてが4 ms以下で合格。外れ値除外なし。初字、外部 echo、512字編集も同じ試行で測定。別途 `bench_completion.measure` で3,000ファイル中のディレクトリ Tab 補完15回。計測中に他のビルド・試験を並行させない。

### 変更前（5d39f7d）

[生データ](baseline-5d39f7d.tsv) は ns。下表は ms、中央値 / IQR / p95（inclusive）。起動の各セット中央値は 3.996041、4.184958、4.180166。2セットと全体で4 msを超えた。

|183回|起動|初字|外部|編集512|
|---|---|---|---|---|
|rush|4.154500 / .384416 / 4.758117|.024292 / .008750 / .041233|1.120292 / .160021 / 1.351267|.036084 / .008271 / .049967|
|Bash|5.476917 / .617937 / 6.073812|.013334 / .002959 / .025288|2.146791 / .252041 / 2.419792|.089208 / .012583 / .107429|

Tab 中央値1.7865 ms、IQR .2564 ms。

### 起動の切り分け（開発中、合否には使わない）

- 子から `execve` 直前の時刻をPTYに送った参考測定（薄いLTO、61回）では fork 1.3277、子の準備 .1793、exec直前からプロンプトまで 2.2873 ms。比較用 `/bin/echo` の同区間は1.4832 ms。プロンプト前の処理だけでなくローダーと実行ファイルを調査した。
- `-fixup_chains`、`-bind_at_load`、`-no_exported_symbols` の交互試験は基準4.496708に対して4.504208、4.459875、4.521583 ms。薄いLTOとサイズ優先の完全LTOも別測定で4.209917、4.359791。いずれも採用せず。
- `build.rs` で macOS の rush のみ未参照 dylib を除去。`otool -L` は libiconv と libSystem から libSystem のみに。単独で4.025500、薄いLTO併用4.008333。空ヒントの短絡も初字が遅くなった回があり見送り。releaseでシンボルを除いた版は1,433,088 bytes、3.835542 / 3.867208 / 4.402959、全体3.983416、Bash 5.322500 ms。全体だけでは合格にしない。追加の端末検査省略案は4.331667で見送り。各回の環境差を含むため削減幅を断定しない。
