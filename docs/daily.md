# 普段の設定と操作

対話起動時のみ `~/.rushrc` を読む。例えば以下をファイルに書くか、プロンプトで 1 行ずつ入力する。対話で入力した設定はそのセッションだけに有効。zsh の関数やエイリアスは継承しない。

```text
alias la='ls -la'
alias ll ls -l
export EDITOR=vi
export PROJECT 'my project'
path prepend '/opt/homebrew/bin'
```

- `la src | cat` は `ls -la src | cat` として動く。コマンド名の置換は 1 段だけ。名前は英数字と `_`（先頭は数字以外）。`unalias la` で解除。右辺はコマンドと固定引数で、パイプや転送、再帰的な展開は含めない。
- `echo $env.PROJECT` のように未引用の引数 1 語で環境変数を読む。`export NAME=VALUE` または `export NAME VALUE` は後続の子プロセスに渡し、`unset NAME` で取り除く。`$name` は引き続き rush の変数。`export PATH=/bin:/usr/bin` は置き換え、`path prepend DIR` / `path append DIR` は既存 PATH の前 / 後に 1 ディレクトリを追加する。`~` や `:$PATH` は自動展開しない。
- 設定ファイルは自分が管理する UTF-8 の通常ファイル（最大 64 KiB、シンボリックリンク不可）。実行するスクリプトではない。空行、`#` から始まる行、設定用の組み込みだけを受け付ける。設定値はリテラルで、誤った行は行番号を出して読み飛ばす。PATH や別名は実際に実行するプログラムを変えるので、信頼できる値だけを書く。
