# 試したコマンドをスクリプトにする

[ドキュメント一覧](README.md) · [スクリプト言語](language.md) · [実行結果の表示](interactive.md#実行結果を調べる) · [検証記録](reports/automation-verification.md)

## 一度取得した結果を表とループで使う

`June sales.json` に次のデータがあるとする。

```json
[{"name":"A B"},{"name":"猫"}]
```

対話では `cat < 'June sales.json'` と入力して、**Enter の前に Alt+L**（または Esc、続けて小文字の l）を押す。`let r = cat < 'June sales.json'` に変わる。再度押すと元の入力に戻る。確定後に `pin-from rows r.stdout`、`table rows json` と実行すれば、取得した結果をそのまま表示できる。すでに通常実行で端末に流した出力は取り戻せない。履歴から呼び出した行を確定すると再実行になる。

入力ファイル名だけを変えて繰り返すには次を `report.rush` に保存する。

```text
for file in argv {
    let r = cat < $file
    if r.status == 0 {
        pin-from rows r.stdout || exit 1
        table rows json || exit 1
        for row in r.json() {
            printf '%s\n' $row.name
        }
    } else {
        exit $r.status
    }
}
```

```sh
cargo run --bin rush -- --check report.rush
cargo run --bin rush -- report.rush 'June sales.json'
```

`name` 列の表に続いて `A B`、`猫` を各1行表示する。複数ファイルを渡した場合も `cat` は各1回。`rows` は固定に成功したときだけ置き換わる。固定に失敗すると前の結果が残るため、`|| exit 1` で表の表示前に停止する。表は UTF-8・256 KiB まで。表示できない場合も反復前に停止し、次のファイルには進まない。表の表示範囲は元データの反復には影響しない。

- **`argv`** はスクリプト名より後の UTF-8 引数の配列。引数なしなら空。ファイル名、空文字、改行、`-` から始まる値をそのまま保ち、値中の `*`、`@name`、`>` などを再解釈しない。呼び出し元のシェルで必要な引用は行うこと。対話設定 `~/.rushrc` はスクリプトでは読み込まない。
- **`pin-from NAME r.stdout`** は `let` や `await` の結果を再実行せずコピーする。`r.stderr`、`let raw = r.bytes()` の `raw` でもよい。`$` は付けない。`r.status` は変わらず、非ゼロ終了の結果も明示すれば固定可能。既存の [pin](workspace.md) と同じく最大16件・1件4 MiB、同名は成功時に置換。永続化は `session save` が必要。

## 編集と検査

- **Alt+L** はプレビュー有効時の単一行・単一の外部パイプライン用。引数を組み直さず `let r = ` を付け外しする。元から `let r = ` で始まる対応行でも外せる。確定すると既存の変数 `r` は通常の代入と同じく置き換わる。`&&`、`||`、`&`、組み込み、関数、式と紛らわしい入力や末尾空白などは変換を控える。説明の上限（96トークン）を超える行には捕捉を追加しない。捕捉時の先頭の標準入力は既定で `null`、`<` 指定時はファイル。標準出力・標準エラー各8 MiBまで。通常パイプを自動で捕捉することはない。
- **`rush --check FILE`** は指定された UTF-8 の通常ファイル（末尾のシンボリックリンク不可）を読み、ブロック、式、パイプ、転送等の構文を検査する。未選択の分岐や関数本体も対象。成功は0、構文エラーは2、ファイル等のエラーは1。編集中は Enter で継続したブロックと Ctrl+J で挿入した行を含め、未確定のブロックを検査用にだけ閉じて同じ構文検査を行う。入力全体が 4,096 バイトを超えるなど、プレビューの上限を超えた場合は検査を省略する。例：`let r = true && printf done` は単一パイプラインではない。検査ではプログラムを起動せず、変数・別名・型・外部コマンドの有無・パスの有効性・実行成否は未判定。通常実行は途中の失敗で先行処理を巻き戻さない。
- **Tab** は `table ` に固定名、`flow ` に記録番号、`await `・`cancel `（`try: await ` なども含む）に未回収ジョブの変数名、`let x = r.` に結果のフィールドや変換を提示する。`pin-from copy r.` なら `stdout` と `stderr`。既に確定したトップレベルの名前と型を使い、本文を読まない。該当なしでもその位置でファイル名に切り替えない。キー操作は `RUSH_NO_PREVIEW=1` で無効。

## 最終段以外の終了理由

```text
let r = false | cat
flow
for stage in r.stages {
    printf 'status=%s signal=%s\n' $stage.status $stage.signal
}
```

`flow` は実プロセスの各段について `[exit 1]`、`[exit 0]` などを表示する。まだ終了通知がない段は `[未回収]`、シグナル終了は `[signal 番号]`。`timeline` のジョブ全体の回収状態とは別。`r.stages` は起動順の配列で、`signal` は通常終了なら `null`。`r.statuses` はコードだけの配列（シグナル時は128＋番号）。例では `[1, 0]` だが `r.status` は従来どおり0。`yes | head -n 1` の上流が停止しても `&&` と `||` は最終段で判定する。

## 改行を含むファイル名

```text
let files = git ls-files -z
for path in files.paths0() {
    printf '%s\0' $path
}
```

`.paths0()` は標準出力またはバイト列を NUL で区切る。空の出力は0件、末尾の区切りは余分な要素にしない。空白・改行も名前の一部。外部コマンド自身のオプション解釈を防ぐには、対応していれば `--` を使う。UTF-8 でない名前があれば置換せず、反復開始前に変換エラーとする。任意のバイト列は通常の `|` や固定後の `@file:NAME` で渡す。
