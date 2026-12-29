# Issue #19 の検証

## 集計の比較（macOS arm64）

実装の比較範囲は `79ac004..b2d12ed`。コマンド全体は [計測スクリプト](../tools/bench_composition.py) の `OLD` と `NEW`、実行例は[使い方](composition.md)を参照。対話で試すファイル名を配列にする箇所を除き、パイプ本体のどの段を関数化のために書き換えたかを数えた。

| 同じ4ファイル、12行 | 変更前 | 変更後 |
|---|---:|---:|
| パイプ本文の書き換え | 2段 | 0段 |
| 外部段の起動数 | 7 | 4 |
| 一時データファイル | 3 | 0 |
| 初回結果までの中央値、各15回 | 115.4185 ms | 57.0132 ms |
| 四分位範囲（inclusive） | 11.2431 ms | 11.6067 ms |

変更後は `python3 -B tools/bench_composition.py after`。表には監査指摘修正後の再測定を採用した（初回 5ba5484 は中央値58.5433 ms、IQR 7.0339 ms、5d1a528 は55.3052 ms、IQR 5.6787 ms、7d2fd4f は61.4764 ms、IQR 2.6123 ms、dc530c7 は54.4716 ms、IQR 5.2749 ms、b231c5f は54.2348 ms、IQR 4.3971 ms、7db0fdc は57.4763 ms、IQR 10.0217 ms、b175799 は52.0177 ms、IQR 3.0079 ms）。最終版では中央値は短縮したが、IQR は基準より0.3636 ms 大きかった。対話の `cat ...$files | sort` をそのまま関数の本体に置き、取得1回、`uniq`、`wc -l` 各1回。全回4起動・0ファイル。これはスクリプトの同期実行で、親とグループを共有する。対話での捕捉やバイト入力など独立したグループでは、外部コマンドとは別に、対象パイプラインごとに rush の内部プロセスが1つ加わる。ローカルでの計測用ラッパー込みの所要時間であり、シェル単体の起動時間でも一般的な高速化の保証でもない。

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
| `caffcf1` 逐次入力 | stream | 1件目への応答がないと2件目を送らない試験、UTF-8 分割、CRLF、未終端、NUL、1 MiB 超・不正 UTF-8、送信側終了23、`try:` と Ctrl+C で回収。 |
| `5ba5484` 統合 | workflow | 対話→関数捕捉→スクリプトで同じ引数列3組、同じ集計。未確定の stream の表示で作用と項目上限を確認。 |

## 初回監査後の再現と修正

`tests/composition_pty.py` の `collisions` と `stream` を macOS と Linux の両方で実行。

1. `fn try x` の通常呼び出しが外部の `demo` を起動し、捕捉だけ関数を呼ぶことを再現。`2ff0c8c` で制御構文を `try:` に分離。通常と捕捉の両方で関数の起動印を1個ずつ、外部 `demo` と `try` の起動印なしを確認。言語予約語8個は関数定義を拒否。
2. `pin p printf x | cd` で外部の `cd` の起動印を確認。`2ff0c8c` で別名解決後に全段を検査。組み込みが先頭・途中・末尾のいずれでも先行段を含め未起動。
3. `rm -i ...$opts` の編集で「確認指定」の表示を再現。`2ff0c8c` で動的引数扱いに修正。`-f` を含む配列で「確認動作は不明」を待ち、未確定のまま取り消し。起動印なし。
4. `alias readit='cat <<< @rows'` が入力指定を保持できないまま受理された。`2ff0c8c` で設定の単純コマンド検査を修正し、`.rushrc` の再読込と対話定義の両方で転送エラーを確認。
5. 送信元が終了して孫だけが stdout を保持した場合に Ctrl+C 後も孫が残留した。また本文の `echo` 出力直後の Ctrl+C が届かず、2秒待つ試験で復帰まで2.005秒を要した。`5d1a528` で内部のグループ維持用プロセスを追加し、対話の同期本文をシェルと同じ前景グループにした。送信元 PID 消失後に割り込み、孫と維持用 PID の消失、プロンプト復帰と次のコマンド成功を確認。本文 `echo` 出力直後にも待ち時間なしで各 OS 5回割り込み、毎回送信元の消失と復帰を確認した。

## 再監査後の修正（7d2fd4f）

展開前後の情報が失われ、実行側ではリストの先頭要素がコマンドに、編集側では未解決の引数が既知の文字列に見えていた。`tests/composition_pty.py` の `provenance` と `src/live.rs` の `dynamic_arguments_do_not_imply_actions_or_types` に比較試験を追加した。

1. `pin p ...$argv` で配列中のプログラムの起動印と終了0を再現。`src/parser.rs` で直接の誤用を拒否し、さらに最初のリスト展開位置を保持して `src/settings.rs` の別名展開時に補正。`src/shell.rs` で `pin` が展開結果を固定名やコマンド名に読み替える前に拒否する。直接・別名・変数・glob・別名定義など8例の失敗で起動印なし。引数位置にある正当な3例では `wrong`、`two words` の2引数をその順に毎回バイト照合。
2. `tee ...$opts log` の「上書き」、`jq ...$opts . | jq .` の `[JSON]`、`<<<` を含む関数捕捉の `stdin=null` を再現。`src/live.rs` と `src/live/definitions.rs` で未解決の引数がある段の作用・出力型・下流との型判定、関数内部の入力を未知として扱う。Rust 16例で既知・相反・未知・引用・前後段を比較。両 OS の PTY 10例で別名経由の tee、jq の前後段、関数の同期捕捉・spawn・stream 等を確定せず取り消し、誤表示と起動印・出力先作成がないことを確認。

## 第3回監査後の修正（dc530c7）

- `alias $spec` が連結した値を読み直して `two\0words\0` と2引数に変えることを再現。`src/parser.rs` で直接書かれた `alias NAME=...` の印を付け、別名展開では消す。`src/shell.rs` と `src/settings.rs` は印がなければ定義文字列の解析前に拒否する。`tests/composition_pty.py` の `alias_values` で変数、固定結果、別名経由、関数経由等7例を終了2・起動印なしで確認。リテラル定義と引数形式の計3例は毎回 `two words\0` と1引数で一致。
- Ctrl+J で先に同名関数や別名を書いてから `let r = tee 'log'` とすると「表示と上書き」「stdin=null」となることを再現。`src/live.rs` で未確定の先行行とセッション確定済みの名前を区別し、実行先等の説明を保留する。`pending_bindings_invalidate_command_and_capture_hints` で関数、別名、解除、再読込、下流の型、継続入力と確定済みの対照を確認。`pending_preview` で Ctrl+J の5例、同じ行で別名を定義する条件列、取消前後の静的表示を比較し、起動・ファイル作成なし。両 OS で合格。

## 第4回監査後の修正（b231c5f）

- macOS で、stdin・stdout を子孫に渡して親が先に終了すると、1,048,577 B が65,536 B で途切れても終了0となる事象を再現。`src/runtime.rs` は送信を直接の子の生存判定から分離。送信中のジョブはまだ完了していないものとして扱い、独立グループでバイト入力を捕捉するときは読み取りスレッドがグループの維持を担当する。両 OS の `tests/composition_pty.py` の `handoff` で、スクリプトと対話の双方で遅延読み取り全量（全256値×4096＋LF）および1 B 早期終了をバイト照合。親 PID 消失を待ってからの Ctrl+C と spawn の cancel で読み手・グループ維持 PID が消失し、元の値も再利用できた。`byte_input` の低 FD 上限試験も再合格。
- 直接の `tee --append log` と、`++` で組み立てた `--append` を別名に渡した `save log` が上書き表示になることを再現。`src/live/definitions.rs` で長いオプションの対応条件、`--`、未知の指定を区別。オペランド後のオプションらしい語は型推測にも使わない。`provenance` の未実行 PTY 6例と Rust 7例を追加して両 OS で合格。別の一時領域で、Linux の GNU tee を使い同じ別名で `old` 行を保ったまま `new` 行が追記されることも確認。macOS の tee に GNU オプション対応を仮定しない。

## 第5回監査後の修正（7db0fdc）

- `cancel` で stdin のみを継承した子孫が残り、逆にバイト入力なしの関数で stdout を継承した子孫を自然終了まで1.37秒待った事象を再現。`src/runtime.rs` で独立グループの維持用ハンドルを送信・捕捉・逐次読み取り側で共有し、どの方向が最後まで残っても中断できるようにした。`tests/composition_pty.py` の `handoff` は全入出力、stdin のみ、関数の stdout のみ、関数の stderr のみの4条件 × Ctrl+C と spawn/cancel、さらに stream の stdout 終了後に stdin だけが残るケースを検査。両 OS とも各9件で親 PID 消失後、子孫の存在を確認してから中断。プロンプト復帰、子孫・維持用 PID 消失、元の値の再利用を確認した。
- `gzip -t report.gz` と `++` で作った `-t` を別名に渡す `verify report.gz` の両方で圧縮・ファイル変更の誤表示を再現。`src/live/definitions.rs` と `src/live.rs` は作用・出力型・下流診断でオプションの検証を共有。整合性検査、一覧表示、圧縮、展開、未知の組み合わせを区別する。Rust の比較10例、`provenance` の直接・別名・下流を含む未確定 PTY 6例を追加し、両 OS で誤表示や実行印がないことを確認した。

## 第6回監査後の修正（8cc6699、e3de0c9、b175799）

再開時の `0867a0f` で次の3点を再現し、`tests/composition_pty.py` の試験を拡張した。修正後は macOS と Linux の両方で合格。

1. `git -C status reset --hard` と `++` で `-C` を連結した別名の両方で状態表示と誤認。`8cc6699` で `src/live/definitions.rs` の説明・警告を同じ Git グローバルオプション解析に統一。`-C` 等の値を消費し、未知のオプションは判定を保留。`git_global_options_do_not_supply_verbs` の10例と `provenance` の未実行 PTY 6例で変更破棄・状態確認・判定不能を比較。実際の Git 操作は行わず、テスト用コマンドの起動印もなし。
2. 親終了後に SIGINT を無視する子孫が stdout を保持すると、Ctrl+C 後も自然終了まで1.359秒待った。`e3de0c9` で維持用プロセスの割り込み処理が有効になってから段を開始。SIGINT で維持用プロセスが自身を停止し、親はその停止通知を受けて、生存中のリーダーが属する独立グループを強制終了する。`handoff` に SIGINT 無視の4例（関数捕捉 stdout、stderr のみ、stdin のみ、spawn 後の await）を追加。親 PID 消失・子孫生存を先に確認し、9秒の自然終了を待たず5秒の制限内にプロンプト復帰。子孫と維持用 PID の消失、元の変数の再利用も確認した。
3. `try: await job` が終了37のみを返し、元の診断文を失うことを再現。`b175799` で非ゼロのチェック付き待機時にジョブの標準エラーを渡す。`failure` で `DIAG_37`＋NUL＋0xff のバイト列が一度だけ届き、標準出力は混入せず、終了37を維持することを確認。関数からも同じ診断と終了コードが届き、後続の書き込みなし。成功時と通常の `await` は非表示のまま。

## 第7回監査後の修正（ea39928、b2d12ed）

- 本文が `await job` の関数で、呼び出し側に `try:` を付けたときだけ終了37の元の診断が失われた。`ea39928` で `src/language.rs` が終了コードとその診断を一緒に返し、評価を中断する `try:` だけが出力するように修正。`tests/composition_pty.py` の `failure` に、関数の内側・外側・両方のチェック、条件分岐・ループ、後続の成功・失敗による置き換えを1段と2段の呼び出しで比較する14例を追加。両 OS で、最終結果が元の失敗なら `DIAG_37`＋NUL＋0xff が一度だけ届き終了37、置き換えたときは誤った診断が混ざらないことを確認。
- `rg -r NEW OLD file` を再帰、`tail -F log` と `tail --follow log` を通常読み取りと誤表示した。`b2d12ed` の `src/live/definitions.rs` でコマンド別に解釈を分離。`provenance` に両 OS で未実行 PTY 10例を追加し、直接指定と `++` を用いた別名の双方で `rg -r` は作用不明、`grep -r` は再帰、`tail -F` と `--follow` は追跡・待機と表示。通常の tail、未知のオプションとも比較し、起動印なし。

## 回帰と片付け（実装 b2d12ed）

- macOS arm64：`cargo fmt --all --check`、`cargo check --locked --offline --all-targets`、`cargo clippy --locked --offline --all-targets -- -D warnings`、`cargo test --locked --offline`（38+4+7+13+9+8 = 79件、子プロセス内の再実行は加算せず）合格。ガイドの6例を debug/release で `--check` と実行（git の一覧は固定出力で代替）。
- Linux 7.0.14-linuxkit aarch64：Docker `rust:bookworm`（sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d、rustc 1.100.1）。必要なソースとローカルのロック済み依存だけを一時領域に準備し、孤児を回収する `--init` を付けネットワークなしで Cargo テスト78件（37+4+7+13+9+8）合格。debug/release とも集計例の `--check` と実行に合格。実機 Linux ではなくコンテナ内の結果。
- 両環境で debug/release の `cargo build --bins --locked --offline` と debug の `tests/*_pty.py` 全9本（automation, composition, daily, interactive, jobs, language, live, results, workspace）合格。逐次入力1/16 MiB 時の `wait4` 最大 RSS は macOS 4080/4096 KiB、Linux 18792/18792 KiB。起動元などの影響を含む指標で、絶対値は OS 間で比較しない。1項目とパイプで処理し、総量分のバッファは作らない。
- 送信元の stderr 待機印を使った Ctrl+C 試験も継続して合格。意図的に別グループに離脱するプロセスは検証対象外。
- 旧版の再ビルド、計測、ガイド、PTY は試験専用の一時領域を使用。Linux 用コピーの消失、コンテナ残数0、Docker Desktop の停止を確認。リポジトリの通常の Cargo ビルド出力と既存の `.pi/` は維持。実設定への反映、push、公開、Issue 更新は行っていない。
