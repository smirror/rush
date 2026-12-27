# rush

Rust で作る、速く、簡単に書ける対話型 Unix シェル。

普段はコマンドを書くだけ。分岐や繰り返しが必要になったら `let`、`if`、`for` を使う。
対話中に組み立てたパイプラインを、そのまま式としてスクリプトに持ち込める設計を目指す。

```text
# 目指す操作例（構文案・未実装）
git ls-files | sort
let files = (git ls-files | sort).lines()
```

- **入力中に確認できる** — 型や副作用をもとに、引数の候補、操作の説明、安全に計算できるプレビューを表示する。
- **既存の CLI が使える** — Unix のバイト列をそのまま流し、必要なときだけ `.text()` や `.json()` で値に変換する。
- **POSIX 互換より移行しやすさを優先する** — 既存のスクリプトは `sh script.sh` や `bash script.sh` で実行する。rush 自体に POSIX 互換モードは設けない。

## 開発状況

初期プロトタイプ。現在はコマンド解析と実行の基盤を整える段階で、上記は完成時の利用イメージ。

- [設計方針](docs/design.md) — 言語、実行モデル、対話 UI の責務と未決事項
- [ロードマップ](docs/roadmap.md) — 現状、実装順、各段階の完了条件

## 実装の参考

- [ytakano/rust_zero](https://github.com/ytakano/rust_zero)
