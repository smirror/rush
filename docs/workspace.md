# コマンドの結果を保存して比較・再利用する

[English](en/workspace.md) · [ドキュメント一覧](README.md)

`pin` を使うと、コマンドの標準出力に名前を付けて、今の rush を終了するまで保存できます。同じコマンドを実行し直さずに、別の結果と比べたり、次のコマンドに渡したりできます。

ここでいう「固定」は、画面上の位置を固定することではありません。rush は全画面表示に切り替えたり画面を消去したりせず、プロンプトの間に結果を追記します。端末をスクロールして、以前の操作と一緒に読み返せます。

## ファイル一覧を比較する

リポジトリのルートで `cargo run --bin rush` を起動し、次の例を 1 行ずつ実行してください。Git が追跡しているファイルの一覧を、`src` だけの場合と `src` に `tests` を加えた場合で比べます。

```text
pin src_only git ls-files src | sort
pin with_tests git ls-files src tests | sort
pins
recall src_only
compare src_only with_tests
compare --side src_only with_tests
wc -l @file:with_tests
pin dir printf '%s' 'src'
git ls-files @dir
unpin dir
```

### 保存する・取り出す

`pin NAME COMMAND ...` は、外部コマンドの標準出力をバイト列のまま保存します。パイプラインの場合は最終段の標準出力を保存します。名前には ASCII の英数字、`_`、`-` を 1〜64 文字使えます。同じ名前を指定すると、以前の内容を置き換えます。

保存できるのは最大 16 件で、1 件の上限は 4 MiB です。`pins` で名前とバイト数を確認し、不要になったら `unpin NAME` で削除して空きを作れます。

`recall NAME` は先頭の 12 行を、各行の先頭約 120 バイトまで表示します。省略した箇所には `…` が付きます。制御文字はエスケープし、UTF-8 として読めない行はバイト単位で表示します。表示を省略しても、比較や再利用には元のバイト列を使います。

### 違いを調べる

- `compare LEFT RIGHT` は表示範囲外も含めて全バイトを比較します。一致すれば `identical` と表示します。違いがあれば、最初に異なるバイトの位置（先頭は 0）と、その前後の抜粋を `-` と `+` で示します。違いがあっても比較自体は成功します。
- `compare --side LEFT RIGHT` は先頭の 12 行を左右に並べ、バイト列が異なる行に `≠` を付けます。端末の幅が 36 列未満なら上下に並べ、最初の違いを示します。
- テキストの差分をすべて見るには、`diff -u @file:src_only @file:with_tests` を使います。

### 次のコマンドに渡す

- **文字列として渡す**には、`@NAME` を引用せず、独立した引数として書きます。UTF-8 の内容全体が 1 つの引数になります。例の `git ls-files @dir` では `src` が渡ります。`'@NAME'` と引用すると、文字どおり `@NAME` が渡ります。
- **ファイルとして渡す**には、`@file:NAME` を使います。元のバイト列を書き込んだ一時ファイルのパスが渡ります。例の `wc -l @file:with_tests` はそのファイルの行数を数えます。NUL を含むデータ、UTF-8 ではないデータ、大きな結果にはこちらを使ってください。

## PNG を取り込む

画像もほかの結果と同じ保存枠を使います。元の PNG をそのまま保存するので、表示に対応していない端末でも比較や再利用ができます。

- **ファイル**からは `image NAME PATH` で読み込みます。
- **Base64** で渡す場合は、`image NAME --base64 DATA` に改行を含まない標準 Base64 の文字列を指定します。端末に貼り付けるのもこの文字列です。クリップボードの画像は自動で読み取りません。
- **macOS のクリップボード**からは、`image NAME --clipboard` を確定したときだけ、一般ペーストボードの PNG を読み取ります。書き換えは行いません。PNG がない場合やほかの OS では、ファイルか Base64 を使ってください。

クリップボードから読み取るには、`image` と `--clipboard` を引用せずに直接入力します。別名、変数、固定した値、`*` などの展開で同じ文字列になっても読み取りません。`--clipboard` というファイルは `image NAME ./--clipboard` で指定できます。

**入力した行は履歴に残ることがあります。** 長い Base64 は行の編集にも負荷がかかります。大きな画像や、内容を履歴に残したくない画像は、通常ファイルのパスで指定してください。

次の例では、1 × 1 ピクセルの PNG を Base64 から取り込み、`cp` でファイルに保存してから読み込み直します。`pixel.png` がない作業ディレクトリで試してください。

```text
image clip --base64 iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=
cp @file:clip pixel.png
image disk pixel.png
compare clip disk
recall disk
cmp pixel.png @file:clip
```

どちらの入力でも `68 bytes` と `PNG 1x1` が表示され、`compare` は `identical` と表示します。

`image` は PNG のシグネチャ、先頭の IHDR と画像の寸法、IDAT と IEND の有無、チャンクの長さを確認します。CRC の照合や画素の復号は行わないため、壊れた画像でも読み込めることがあります。

## 端末に画像が表示される条件

`image` と PNG の `recall` は、次の条件をすべて満たすときだけ、バイト数と寸法に続けて画像の表示命令を送ります。

- 標準出力が端末につながっていて、`TERM` が `dumb` ではありません。
- `TERM_PROGRAM=iTerm.app`（iTerm2 の OSC 1337）または `TERM=xterm-kitty`（Kitty graphics protocol）です。iTerm2 では画像の表示許可を求められることがあります。
- `TMUX` と `STY` がどちらも未設定です。
- PNG は 256 KiB 以下で、幅と高さがそれぞれ 4096 ピクセル以下です。

条件を満たさない場合はバイト数と寸法だけを表示します。入力方法や、比較・再利用の仕方は変わりません。

表示枠は最大 32 列 × 8 行です。端末のセルの縦横比によって見え方が変わります。rush は環境変数を目安にするだけで、端末に対応状況を問い合わせたり、描画の成功を確認したりはしません。スクロールして画像を見返せるかどうかも端末によります。

対話中の操作は[対話操作](interactive.md)、保存した結果をスクリプトで使う方法は[自動化の例](automation.md)をご覧ください。
