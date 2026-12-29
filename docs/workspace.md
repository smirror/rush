# 結果を固定して比較・再利用する

[ドキュメント一覧](README.md) · [対話操作](interactive.md) · [自動化の例](automation.md)

`pin` はコマンドの標準出力を名前付きのバイト列として、今の rush が終了するまで保持する。表示はプロンプトの間に追記する。全画面表示への切り替えや画面の消去は行わないので、端末のスクロールバックで以前の操作と一緒に読み返せる。ここでの「固定」は画面上の位置を固定することではない。

## 開発中のファイル一覧を比べる

リポジトリのルートで `cargo run --bin rush` を起動し、以下を 1 行ずつ実行する。`src` だけを対象にした場合と `tests` も含めた場合のファイル一覧を比較する。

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

- `pin NAME COMMAND ...` は外部コマンド、またはパイプラインの最終段の標準出力を固定する。`pins` は名前とバイト数を一覧表示する。名前は ASCII 英数字、`_`、`-` の 1〜64 文字。同名で再度固定すると置き換わる。保存枠は 16 件、1 件あたり 4 MiB まで。`unpin NAME` で枠を空けられる。
- `recall NAME` はテキストの先頭 12 行を、各行の先頭約 120 バイトまで表示する。省略箇所には `…` を付ける。制御文字はエスケープし、非 UTF-8 の行はバイト単位で表示する。
- `compare --side LEFT RIGHT` は先頭 12 行を横に並べる。`≠` はバイト列が異なる行。幅 36 列未満では縦に並べ、最初の違いを報告する。表示を省略しても比較と再利用には元データを使う。
- `compare LEFT RIGHT` は表示範囲外も含めてバイト単位で比較する。一致なら `identical`、異なる場合は最初の差の位置（先頭が 0）とその付近の抜粋を `-` と `+` で示す。差があっても比較自体は成功する。全差分が必要なら `diff -u @file:src_only @file:with_tests` を使う。
- 引用しない独立した引数 `@NAME` は UTF-8 文字列を 1 引数として渡す。`'@NAME'` なら文字どおりに渡す。NUL を含むデータ、非 UTF-8、大きな結果には `@file:NAME` を使う。コマンドには元のバイト列を書き込んだ一時ファイルのパスが渡る。表示上の省略やエスケープは、保存内容に影響しない。

## PNG を入力する

macOS では `image NAME --clipboard` を確定すると、その時だけ一般ペーストボードの PNG データを読み取る。書き換えや自動取得はしない。`image` と `--clipboard` は引用せず直接書く。別名、変数、固定した値、`*` などの展開結果では読み取らない。同名のファイルなら `image NAME ./--clipboard` と指定できる。PNG 以外だけが入っている場合や他の OS では、ファイル指定または Base64 を使う。

`image NAME --base64 DATA` には改行を含まない標準 Base64 を入力する。端末から貼り付ける場合も貼るのは Base64 のテキストで、クリップボードの画像を自動取得する機能ではない。次の例は 1 × 1 ピクセルの PNG。`cp` で同じ内容のファイルを作り、`image NAME PATH` でもう一度読み込む。`pixel.png` がない作業ディレクトリで試す。

```text
image clip --base64 iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=
cp @file:clip pixel.png
image disk pixel.png
compare clip disk
recall disk
cmp pixel.png @file:clip
```

どちらの入力でも `68 bytes` と `PNG 1x1` が表示され、`compare` は一致を報告する。画像はほかの結果と同じ枠に元の PNG として保存する。`image` は PNG のシグネチャ、先頭の IHDR と寸法、IDAT と IEND の有無やチャンクの長さを確認するが、CRC の照合や画素の復号までは行わない。壊れた画像でもこの確認を通ることがある。

**入力行は履歴に残り得る。** 長い Base64 は行編集にも負担がかかるので、大きな画像や内容を履歴に残したくない画像は通常ファイルのパスで指定する。

## 端末による表示の違い

`image` と PNG の `recall` は、次の条件がすべて成立するときだけ、文字情報の後に画像表示命令を送る。

- 標準出力が端末で `TERM` が `dumb` ではなく、`TERM_PROGRAM=iTerm.app`（iTerm2 の OSC 1337）または `TERM=xterm-kitty`（Kitty graphics protocol）。iTerm2 が画像の表示許可を求めることがある。
- `TMUX` と `STY` がどちらも未設定。
- PNG が 256 KiB 以下で、幅と高さがそれぞれ 4096 ピクセル以下。

表示枠は最大 32 列 × 8 行。端末のセルの縦横比によって見え方が変わる。環境変数は目安であり、端末への対応状況の問い合わせや描画成功の確認はしない。画像がスクロールバックにも残るかどうかは端末に依存する。上の条件を満たさないときはバイト数と寸法のみを表示し、入力経路、比較、再利用は変えない。

## 疑似端末で確認する

```sh
cargo build --bin rush
python3 tests/workspace_pty.py
```

テストは `target/debug/rush` を疑似端末で起動し、`TERM=xterm-256color`、`TERM=xterm-kitty`、iTerm2 条件で実際に入力して出力を調べる。貼り付け、ファイル入力、比較、引数としての再利用、表示の上限、画面消去の有無、画像命令の送信内容を確認する。実際の端末エミュレーターでの描画やスクロールバックの保持を検査するものではない。

## macOS での別途の実測

- `cargo test --bin rush workspace::` の専用テストでは `NSPasteboard` に一時的な名前付き領域を作って空の場合の失敗と PNG の読み出しを確認した。ファイルと Base64 から取得した同じ 68 バイトの PNG と一致した。一般ペーストボードは読み書きしなかった。
- [静止画の確認手順](../tools/check_terminals.py)では `image test blocks.png` を実端末で実行。テスト専用ウィンドウだけをキャプチャし、96×48 の左右 2 色の PNG と寸法表示を検査した。iTerm2 ではピンク 12,544 画素・緑 12,546 画素、Apple Terminal では 0・2 画素。両方で `PNG`、`96x48`、`FINISHED` を OCR で確認し、画像と文字のフォールバックを区別した。Kitty については PTY のみ。
- この測定回では判定後に Terminal ウィンドウの終了操作がタイムアウトしたため、対象タイトルを照合して別途閉じた。再試行で OCR の読み取りが不安定だったため、別のレイアウト判定も試すよう変更した。変更後の自動手順全体の再合格は未確認。手順は通常テストには含めず、画面収録とウィンドウ操作の権限、iTerm2、Tesseract がある環境で、Terminal を閉じてから明示的に実行する。
