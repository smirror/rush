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

### 監査前の検証版（3546b4861a49ac4daaf44a5252bc9c8516155bb7）

同じ `tools/bench_gate.py`、既定の release 実行ファイルで測定した。3セットの中央値は **3.819833 / 3.879333 / 3.561708 ms**、全体 **3.762583 ms**。すべて4 ms以下。[全サンプル](final-3546b48.tsv)を用いて各セット61件と全体183件の中央値を ns 単位でも再計算した。この測定後、同版の配布物内の macOS バイナリが測定したファイルとバイト単位で同一であることも確認した。

|183回|起動|初字|外部|編集512|
|---|---|---|---|---|
|rush|3.762583 / .503292 / 4.330634|.022542 / .005249 / .040579|1.037667 / .170064 / 1.287517|.037958 / .010146 / .055383|
|Bash|4.753000 / .643104 / 5.818917|.012500 / .004041 / .025937|1.897459 / .275147 / 2.289283|.087958 / .012145 / .115655|

Tab 1.2973 ms（IQR .0594）。基準との中央値差は起動 −.391917、初字 −.001750、外部 −.082625、編集 **+.001874**、Tab −.4892 ms。起動 IQR は **+.118876** ms。p95 は4 ms超。Bash の起動も −.723917 ms で、差を実装の効果だけとは判断できない。

負荷変動も含む。[高負荷時](loaded-bddbb4a.tsv)の後、3546b48 の[回復途中の測定](recovery-3546b48.tsv)も 5.061375 / 4.490625 / 4.061750、全体4.482833、Bash 5.922166 ms、Tab 1.4775 ms で未達。Mac の CPU idle がほぼ0%から64.64%まで回復してから、バイナリ・測定区間・閾値・試行数を変えず再測定したのが上の合格記録。別の処理は停止せず、負荷の高い回の標本を取り除いて合算していない。常時4 ms以下の保証ではない。

### 起動の切り分け（開発中、合否には使わない）

- 子から `execve` 直前の時刻をPTYに送った参考測定（薄いLTO、61回）では fork 1.3277、子の準備 .1793、exec直前からプロンプトまで 2.2873 ms。比較用 `/bin/echo` の同区間は1.4832 ms。プロンプト前の処理だけでなくローダーと実行ファイルを調査した。
- `-fixup_chains`、`-bind_at_load`、`-no_exported_symbols` の交互試験は基準4.496708に対して4.504208、4.459875、4.521583 ms。薄いLTOとサイズ優先の完全LTOも別測定で4.209917、4.359791。いずれも採用せず。
- `build.rs` で macOS の rush のみ未参照 dylib を除去。`otool -L` は libiconv と libSystem から libSystem のみに。単独で4.025500、薄いLTO併用4.008333。空ヒントの短絡も初字が遅くなった回があり見送り。releaseでシンボルを除いた版は1,433,088 bytes、3.835542 / 3.867208 / 4.402959、全体3.983416、Bash 5.322500 ms。全体だけでは合格にしない。追加の端末検査省略案は4.331667で見送り。各回の環境差を含むため削減幅を断定しない。
- 3ccb668 では起動5.664292、Bash 7.268250 ms。高負荷時に shell を使わず同じ環境設定・PTY で `/bin/echo` にプロンプトだけを書かせても61回の中央値8.337416 ms。同時期の61回では rush 9.0676、Bash 11.5642 ms。bddbb4a の高負荷時は19.886333 / 19.258833 / 19.581083、全体19.581083、Bash 29.027084 ms。Tab はタイムアウト。これらを合格扱いしない。

## 機能と回帰の確認

- `637b513` の `src/dispatch.rs` で言語操作、関数、組み込み、外部の区分と1段の別名置換を共有。`tests/composition_pty.py` で同名衝突、明示パス、組み込みの適用条件18例、ジョブ16例と pin 4例、競合する grep / uniq、未知オプション、出力先と下流の型を未実行で比較。`tests/automation_pty.py` で Alt+L、Tab、非実行検査。候補表示は関数本体を実行しない。
- `2ffa46b` で捕捉・逐次反復の中断、回収、入出力の寿命管理を共有。`tests/jobs_pty.py`、`tests/composition_pty.py` で停止・再開、端末復帰、待機だけの中断、入出力の継承、SIGINT無視の子孫、PID・FD回収を照合。
- `ac1b93c`、`bb03814` で `return` と関数段。`tests/language.rs`、`tests/functions_pty.py` で分岐・配列・逐次・入れ子からの復帰、直接 / 捕捉 / spawn のバイナリ両出力と引数、終了37、別名、未対応形で同名外部の未起動、関数3段の終了23/24/25、先頭・途中・末尾の各位置で2 MiB超のバイト一致、短絡、早期終了、作業ディレクトリの隔離を確認。
- `3e44628`、`3ccb668` の `tests/binary_pty.py`、`tests/large_pty.py` で NUL、CR、空項目、非UTF-8、64 KiB・1 MiB 境界と超過、末尾未終端。先頭ブロックの出力が観測されるまで次のデータを送らない送信側を1回起動。9,437,194バイトをそのまま、またはASCII大文字化して2回利用し全量照合。利用者指定の出力以外に一時データファイルなし。送信側の失敗28と最初の1バイト後のCtrl+Cでも終了と回収を確認。
- 83ab2cf の `tools/regression.py` は macOS 82件、Linux 81件、両OSの全12 PTY合格。初回ブロック観測はそれぞれ305.1 / 13.7 ms（単発、OS間の性能比較用ではない）。`wait4` の1 / 32 MiB処理時のピークは macOS 4528 / 4528 KiB、Linux 41632 / 41632 KiB。OSの高水位には exec 前の起動元プロセスも影響し得る。同一環境での差を判定した。`tools/check_composition.py` で79ac004と現行の引数・入力2列・出力2列（10 / 24 / 24 / 4 / 9バイト）が一致。ガイドの8ブロックも両ビルドで `--check` と実行を確認した。
- 追加試験では、関数段内部の逐次送信側が別グループに残り、cancel が自然終了まで3.239秒待つこと、通常の前景パイプでも Ctrl+C 後に子が残ることを再現した。`3f2f912`、`bddbb4a` で管理用のパイプの正常解放と所有者消失を区別し、前景の関数パイプにも管理対象を残す。`tests/functions_pty.py` に入れ子の送信側・本文・spawn と前景端末読み取りを追加。SIGINTを無視する子のPID消失と、12秒の自然終了を待たず次入力に戻ることを検査する。

## 監査前の回帰・配布（3546b48）

- macOS arm64: `python3 -B tools/regression.py`。fmt、check、Clippy（警告はエラー）、Rust 82件（38+4+7+16+9+8）。Linux aarch64: `python3 -B tools/linux_regression.py --without-lints --package`。通信なし、`rust:bookworm`（`sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d`、Rust 1.100.1）、check と Rust 81件。差は macOS 専用のペーストボード試験。Linux 最小イメージにない rustfmt / Clippy は macOS で検査した。
- 両OSとも debug / release ビルド、各版で旧・新集計スクリプトの実行とバイト照合、debugで全12 PTY（automation、binary、composition、daily、functions、interactive、jobs、language、large、live、results、workspace）が合格。高負荷時には macOS の並行単体試験で live 3件、別の回で composition PTY が失敗した。時間制限は緩めず自動化の単体試験を直列化し、両OSの全工程を通した。
- 大容量の2通りの出力各9,437,194バイト一致、初回観測 macOS 223.3 ms / Linux 5.0 ms。1 / 32 MiB 処理時ピーク 4496 / 4640 KiB、41564 / 41564 KiB。既存行反復の1 / 16 MiB 時は4256 / 4352、19324 / 19324 KiB。Linux の試験コンテナ残数0、一時領域消失、起動した Docker Desktop は停止。中間版の試験用アーカイブはハッシュ照合後に片付けた。
- [配布手順](distribution.md)。`target/dist/` で両 tar.gz と各 `.sha256` を生成。展開先で移行、集計、関数の終了コードを確認。`BUILD.txt` のSHA、両チェックサムを照合。アーカイブ自体は公開対象に含めない。以下の SHA-256 は今回の生成物を識別する値で、別ビルドの同一性を保証するものではない。

| tar.gz | SHA-256 |
|---|---|
| `rush-3546b4861a49-macos-arm64.tar.gz` | `35ca5ecf1bd4b155a557da68eeffc3913af848b0c470faaca9d48c896bbabc35` |
| `rush-3546b4861a49-linux-aarch64.tar.gz` | `72414fb5b0b4b9beffd3fd535fd97649912262268989f2f6013b2483fe84f241` |

## 公開範囲

公開対象は `smirror/rush` の `refs/heads/main`。`8a57ff4..3546b48` は従来の50件と今回の13件。Issue [#18](automation-verification.md) の7項目、[#19](composition-verification.md) の6項目に加え、上記変更、テスト、CI、配布手順を含む。実設定変更、バイナリ公開、タグ追加、他ブランチ更新は行わない。

### 最初の公開と CI 用試験修正

- `8a57ff4..3232db8` の64コミット・48パス、途中の版を含め236個の blob を照合。先行50件を含め非公開パス、ローカルデータ、認証情報の混入を検査した。GitHub の認証ユーザー・所有者が `smirror`、書き込み権限あり、push先が `https://github.com/smirror/rush` の1件、対象が `refs/heads/main` と確認。通常 push 後の `git ls-remote` と GitHub の ref はどちらも `3232db8b0831de2e1983b710f475541bde7db56b`。その後 [#18 の7項目](https://github.com/smirror/rush/issues/18#issuecomment-8175316730) と [#19 の6項目](https://github.com/smirror/rush/issues/19#issuecomment-8175317532) の完了内容を記載し両方 CLOSED / COMPLETED を確認した。
- [最初のCI](https://github.com/smirror/rush/actions/runs/52455602137) の Ubuntu で `printf` が10万桁の幅指定を拒否。`7f77df6` は `src/navigation.rs` の `#[cfg(test)]` 内だけで、同じ10万バイトを `dd` で供給した。[次のCI](https://github.com/smirror/rush/actions/runs/52455998793) では Ubuntu の PATH 補完試験が失敗。`bdad131` は `tests/daily_pty.py` のみ。printenv への別名シンボリックリンクに依存せず実行名を固定した。変更ごとに単一ファイルの差分・親 SHA・所有者・push 権限・URL・リモートの更新前 main を確認して通常 push した。`git ls-remote` と GitHub API の照合結果は順に `7f77df69fb52b4c62f028fa09178578f07dff51c`、`bdad1311328b6d4c4db561dc0e4a7b9c17c56d28`。両 Issue とも再取得で closed / completed。
- `bdad131` で macOS 82件・Linux 81件とそれぞれ PTY 12本、debug/release の集計を再実行して合格。macOS の release 両バイナリは3546b48の配布物とバイト一致。[GitHub Actions 52456346159](https://github.com/smirror/rush/actions/runs/52456346159) も macOS・Ubuntu とも success。

## 第1回監査後の実装（b3cddf3352b617268500d67d13036775d241c349）

1. `f > existing` で実行すると内容が変わるのに、確定前は関数の説明だけだった。`pin p cat | f` も「結果を固定」と表示され実行時は全段拒否だった。`src/live.rs` で関数本体の不明な作用と、適用される転送を分離した。pin の判定はパイプ全体で保持し、後段が外部以外なら実行不可と表示する。`&&` / `||` でリセットする。
2. `sed -e's/i/x/' data` は `iii` を読み `xii` を出力するだけなのに「直接編集」と警告した。`src/live/definitions.rs` で `-e` / `-f` の連結値・次語と長いオプションの値を分離し、警告と作用説明で同じ判定を使う。未知の引数中の文字をフラグとして扱わない。転送の警告は独立。
3. `tests/functions_pty.py::preview` で未確定中の内容保全と起動印なし、確定後の上書きと追記、別名・中間段を含む pin 拒否と全段未起動、sed の出力と元ファイルの不変を照合。既知・未知・引数消費、chmod / rm / find の未実行反例も確認した。短い時間判定を含む単体試験が開発中1回失敗、個別再検査と両OSの最終回帰は合格。

### 監査後の起動再判定

[全標本](gate-b3cddf3.tsv)。同じ条件で61回×3セットの起動中央値は **3.669875 / 3.817792 / 3.449875 ms**。183回全体も **3.644834 ms** で判定4か所すべて合格。単位 ms、中央値 / IQR / p95。

|183回|起動|初字|外部|編集512|
|---|---|---|---|---|
|rush|3.644834 / .589020 / 4.343546|.021833 / .004250 / .032891|.967000 / .120792 / 1.217667|.035917 / .006000 / .049208|
|Bash|4.632250 / .610770 / 5.306942|.011625 / .002439 / .018625|1.786000 / .225333 / 2.105562|.084959 / .008688 / .103921|

Tab 1.5061（IQR .0729）。対 5d39f7d で起動中央値 −.509666、IQR は +.204604。Bash も高速であり、効果量を実装だけに帰属させない。p95 は依然4 ms超。

### 監査後の両OS回帰と配布物

- `tools/regression.py`（macOS）: fmt、全ターゲットの check と Clippy、Rust 82件、全12 PTY 合格。`tools/linux_regression.py --without-lints --package`（同一 Linux イメージ）: check、Rust 81件、全12 PTY 合格。両方で debug / release のビルドと集計のバイト照合、追加した未確定表示と実行結果の試験も合格。9,437,194 B×2一致、初回観測 macOS 35.0 / Linux 5.1 ms、1/32 MiB のピーク macOS 4048 / 4064、Linux 41532 / 41532 KiB。試験コンテナと一時コピー残数0。
- `target/dist/rush-b3cddf3352b6-macos-arm64.tar.gz` SHA-256 `5b40f26a934e0631a4d9c2f1a1498ed493fd6de4c582daee42e579e5db024b1f`、`rush-b3cddf3352b6-linux-aarch64.tar.gz` SHA-256 `0351f25405b0ed08afdff8c1c6f6280b49b6d2442de577f532aec77d8c8d85a4`。両方で展開先から移行・集計・関数段の検査と実行、チェックサム照合に合格。
- 実装と記録を区別するため、最終公開の直前・直後の照合（対象範囲、push、リモート SHA、Issue、CI）はコミット自身の SHA を埋め込まずローカル `target/verification/` に保存する。同じ場所に `b3cddf3-macos.txt` と `b3cddf3-linux.txt` の回帰記録がある。`bdad131..eaf3c8e` は通常 push 済み（公開先 `eaf3c8e7b2894f3c2a367e8c0fe2339b28de72b8`、両 Issue とも CLOSED / COMPLETED）。

## 第2回監査後の実装（8dbefbddfe020ad8c07214fe1c0b282cb9ec479e）

### 再現と修正

`eaf3c8e` の隔離PTYで次の現象を再現。実在のリポジトリやデータを操作せず、試験用のプログラムとファイルを使った。

1. `./jobs > existing` は「外部パス・作用不明」だけを表示し、確定時には既存ファイルを上書きした。`b748a78` で `src/live.rs` の段の転送とコマンドの作用判定を分離。作用の判定を早く終える場合も、実行可能な段の転送先と警告を残す。関数、外部パス、別名、捕捉、パイプを両OSで試験した。
2. `pin p cat &` と `pin p` は確定前は固定すると表示、実行時は usage で終了。`src/dispatch.rs` の使用条件と `src/workspace.rs` の固定名・件数判定を実行と表示で共有。末尾の `&` はパイプ全体を拒否する。`tests/preview_pty.py` で転送5例、別名・空の実行名・不足・バックグラウンド・不正名など拒否14例と正常3例を比較。確定前後の内容と起動印を照合した。
3. `git reset --unknown --hard`、`git reset --soft --hard` が変更破棄の警告を出した。`src/live/definitions.rs` で Git のグローバル引数だけでなく、reset のモード・未知指定・リビジョン数・`--` の位置も先に検査。`tests/preview_pty.py` の Git 32例は既知・競合・未知、別名、下流 `wc`、転送警告の独立性を比較した。入力を破棄し Git の操作は一切実行していない。

### 起動を再測定

Mac の Rust はこの回 1.101.0（基準の1.99.1とは異なる）。測定区間、PTY 設定、試行数と判定条件は変更していない。`b748a78` の[初回](gate-b748a78.tsv)は183回中央値4.051167 ms。[Linux試験後](gate-b748a78-postlinux.tsv)も全体3.931125だが第2セットが4.002084で未達。PATH遅延と空ヒント短絡の[併用案](gate-lazy-path.tsv)も第3セット4.232833で未達。空ヒント短絡を外し、`8dbefbd` では継承した PATH の取得だけを明示 Tab が必要とする時点に遅延。セッションで設定・解除した PATH はそちらを使う。単体試験で初回ヒント、Tab、上書き、解除を検証した。

[最終測定](gate-tab-only.tsv)：起動中央値は各61回で **3.884333 / 3.729667 / 3.956291 ms**、全183回で **3.826916 ms**。4条件すべて合格。測定後の追加はテストのみで、再ビルドした release の SHA-256 と配布物内のバイナリも測定時と一致。単位 ms、中央値 / IQR / p95。

|183回|起動|初字|外部|編集512|
|---|---|---|---|---|
|rush|3.826916 / .441688 / 4.411180|.030083 / .009770 / .040917|1.067791 / .147813 / 1.263846|.035000 / .008729 / .048329|
|Bash|4.912000 / .516916 / 5.602009|.019042 / .008833 / .031571|1.948833 / .277854 / 2.291767|.092709 / .018083 / .110967|

Tab 1.7812 ms（IQR .1426）。5d39f7dとの差：起動 −.327584、初字 +.005791、外部 −.052501、編集 −.001084、Tab −.0053 ms。起動のIQRは +.057272、p95 は4 ms超。Bash も変動しており、実装だけの効果や常時4 ms以内を示すものではない。

### 第2回の回帰・配布

- `tools/regression.py`、`tools/linux_regression.py --without-lints --package`。macOS 83件（39+4+7+16+9+8）と Linux 82件（38+4+7+16+9+8）、両OSすべての13 PTY、debug/release のビルドと旧新集計バイト照合に合格。macOS は fmt/check/Clippy、最小 Linux イメージは check のみで fmt と Clippy なし。Linux はローカル `rust:bookworm`（`sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19`、Rust 1.101.0）。コンテナと一時コピーの残数0、起動済み Docker はそのまま。大容量試験の9,437,194バイト×2一致、初回観測221.1 / 4.8 ms、1 / 32 MiB 時のピーク macOS 4144 / 4304 KiB、Linux 41572 / 41572 KiB。
- `target/dist/rush-8dbefbddfe02-macos-arm64.tar.gz` SHA-256 `8c1f42f62dd13eeb57590fb5a84af3e0a963bdb0bbf28d3a90f8fd12fb94252e`、`rush-8dbefbddfe02-linux-aarch64.tar.gz` SHA-256 `6233fcd51ff619e7c901d690a54a95ce3a7f4b5e1669c6ee46731cf3daf853b1`。両OSで展開先の移行・集計・関数段を検査し実行した。
- ローカル証拠は `target/verification/8dbefbd-{macos,linux,prepush,published}.txt` と `tab-only-binary.sha256`。記録追加後の公開先は `68b9b889c06365daae3d0fd84250b63cae43f2c9`。両 Issue は CLOSED / COMPLETED。Actions 52460448380 の両ジョブも成功。

## 第3回監査後の実装（60e916443ff388161b8bcfa07f767fd2940f27e6）

### 再現と検証

- **関数の短絡**。68b9b88 で本体が `false || printf ok` の関数を直接実行すると `ok` / 0、捕捉・spawn・stream は「式には単一のパイプラインが必要です」/ 2。`a6c6e2c` では `src/language.rs` の展開対象を `Shell::single_pipeline` で既存の捕捉文法に合う場合に限定した。`tests/functions_pty.py` で6本体 × 直接・入れ子 × 通常・捕捉・spawn・逐次の48通りを照合。引用した演算子を含む引数、最終段による短絡、標準出力・エラー、終了0/1/23/31、短絡で飛ばすコマンドと同名外部の未起動を確認。式の直下で条件リストを許可したわけではない。
- **組み込みの引数**。`exit invalid`、`reload extra`、`suggest invalid` が確定前には終了・置換・設定変更、実行時は usage。`60e9164` の `src/dispatch.rs` で作用の実行前に引数を解釈し、設定も `Settings::prepare` で変更内容の検査と適用を分離。入力時にファイル・PATH を調べない。`tests/preview_pty.py` で20種類の拒否を直接と別名で比較。未確定時の拒否、確定後のエラー、REPL 継続、環境値・履歴候補・固定内容の保全に加え、正しい suggest off と reload が実際に効くことを確認。試験で履歴候補が検索上限100件を外れたため、上限は変えず検査用履歴を各例で追加した。
- **作用の不確実性**。`rm -r --unknown victim` と `rm -r --help victim` は確認方法が不明でも再帰削除を断定していた。`src/live/definitions.rs` の削除判定を任意値にし、未知なら作用と対象を断定せず、独立した再帰・強制指定の存在だけを注意表示。`find` の `-delete` も複合式では断定しない。`tests/preview_pty.py` の未知・動的18例、確認方法の競合や `--` を含む既知4例、`tests/functions_pty.py` の find 例は入力のみ。ローカルの代替プログラムも未起動、対象ファイル不変。

### 回帰・配布

- 両 OS とも Rust 1.101.0、Linux は第2回と同じイメージ。macOS で fmt/check/Clippy と Rust 83件、隔離 Linux で check と Rust 82件（イメージにない fmt/Clippy は省略）。両 OS とも debug/release、各版の旧新集計バイト照合、全13 PTY 合格。大容量の初回観測は macOS 213.7 ms / Linux 4.9 ms、9,437,194 バイト×2の出力が一致。1→32 MiB のピークは 4160→4176 / 41580→41580 KiB。コンテナと一時コピーは片付け、既に稼働中の Docker は維持。
- `target/dist/rush-60e916443ff3-macos-arm64.tar.gz` SHA-256 `7dc286be5ed347d5410fdee1f2641599721d4e6cb44906ecf6dd45f00548243a`、`rush-60e916443ff3-linux-aarch64.tar.gz` SHA-256 `c15a6a43c5d120c1485c2fb7eae35b2a112c902ef06d78b62bc93807ad333266`。各OSで展開後の移行・集計・関数段を実行、両方の BUILD とチェックサムを確認。macOS は展開した実行ファイルでも3件の修正を再試験し、隔離領域の消失を確認した。記録は `target/verification/60e9164-{macos,linux,extracted}.txt`。

### 起動の切り分け

[配布作成後](gate-60e9164.tsv) の183回中央値4.110250 ms、[Linux試験後](gate-60e9164-postlinux.tsv) も4.053042 msで未達。`-Ccodegen-units=1` は 1,585,856→1,502,624 バイトだが、交互61回の中央値は既定4.314667 msに対し4.328542 msで不採用。既定に再ビルドし、Mac の配布物内と同じ SHA-256 `4882c895b4139c87ba3abbcd1ef368018c37012d988815bd09f9ca32f8e25720` を確認。別途、前回合格の8dbefbdと交互に61回測ると前回版4.297542、今回版4.371958 ms。対照版も4 ms超のため、今回の差分だけでなく環境差を含む。参考試験はいずれも合否判定に混ぜていない。

[3回目](gate-60e9164-recovery.tsv) は3.946750 / 4.011500 / 4.073541、全体4.023083 msで未達。rush 本体のみサイズ優先 `-Copt-level=s`（既定4.021583→4.087167）、引数ありの入口と初期描画の解析を別関数に分離（4.328083→4.410917）も交互61回で改善せず不採用。試験差分を戻し既定版の SHA-256 を再照合した。別の対照試験で、同じ PTY・HOME・exec 前処理を使い `/bin/echo` にプロンプトだけを出力させると中央値3.597167 ms、同じ61組で rush 4.242916、Bash 5.758375 ms。シェルを起動しなくても測定区間の多くを使っている。`target/verification/60e9164-{units,control,opt-s,repl,fork}.txt` に参考値を保存した。

[既定版復元後](gate-60e9164-restored.tsv) は3.877250 / 3.975750 / 4.034500、全体3.975750 ms。第3セットが閾値を超え、全体だけで合格にしていない。さらに両配布物を同じ一時ディレクトリに展開して交互比較したところ、8dbefbd と60e9164の起動中央値は4.197041 / 4.195417 ms、全試行動作を含む子プロセス側の非自発的コンテキスト切替の中央値はどちらも20回。`target/verification/60e9164-pagein.txt`。CPU idle の10秒間の観測値は58.67%で、他処理を止めたり測定中に試験を並行したりしていない。

[ビルド・試験を5分以上休止](gate-60e9164-cooled.tsv) しても3.868000 / 4.093542 / 4.204833、全体4.058208 ms。初回描画前の言語スコープと補完情報の生成を遅延させる案は交互61回で4.015542→4.133292、同じディレクトリでも3.837708→3.902292 ms。差分を破棄し、[既定版の再ビルド](gate-60e9164-snapshot-control.tsv)（配布物の実行ファイルと同じハッシュ）で3.918917 / 4.056500 / 4.165209、全体4.030875 ms。

- `target/verification/60e9164-{phases,internal}.txt`。参考計測61回で fork 直前→exec 直前1.745625、exec→端末のペーストモード有効化を観測2.110625、そこからプロンプト受信まで0.035209 ms。隔離コピーに単調時計を挿入した別計測では `main` →初回 `readline` 呼び出し直前だけなら49 µs。2回目以降の描画も記録してしまった初期試験を棄却し、各プロセスで最初の1件のみが記録されたことを確認した。区間の中央値の和を合否に使っていない。
- `target/verification/60e9164-{paired-baseline,loader}.txt`。同じ現行コンパイラ・依存で旧ソース5d39f7dと比較すると4.367791→4.367542 ms。別途 `-Copt-level=z -Ccodegen-units=1` は1,290,288バイトまで縮むが、編集512字の中央値が0.046292→0.071708 ms、起動のペア差中央値も+0.042084 ms。`-bind_at_load` と `-fixup_chains` の併用も +0.130708 ms。両案とも不採用。
- 前回合格3セットと上記未達6回18セットで両シェルの起動中央値の相関は0.833。Bash単独61回の中央値4.986042 msは前回の範囲内だったが、[同じ既定条件の本測定](gate-60e9164-reference.tsv) ではBash 5.383541、rush 4.052333 / 4.145917 / 4.181625、全体4.140625 msで未達。対照値で正規化せず、試行を除外しない。
