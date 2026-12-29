# 検証・性能測定の記録

[ドキュメント一覧](../README.md) · [検証と配布](../distribution.md) · [ロードマップ](../roadmap.md)

[macOS の起動時間と対話の応答](startup-measurements.md)に、4 ms の判定方法、各版の結果、負荷による変動をまとめています。自分の環境で試す場合は[測定手順](../distribution.md#起動速度の測定)を参照してください。

各記録は検証当時の実装と環境に基づくもので、現在の開発版の性能を保証するものではありません。

| 対象 | 記録 |
|---|---|
| Phase 0〜4：初期実装 | [実装と公開先の照合](verification.md) · [対話性能](performance.md) |
| Phase 5〜7：日常操作・入出力・移行 | [動作検証](daily-verification.md) · [対話性能](daily-performance.md) |
| Phase 8〜10：対話機能の拡張 | [動作検証](interactive-verification.md) · [対話性能](interactive-performance.md) |
| Issue #18：対話から引数付きスクリプトへ | [検証と性能比較](automation-verification.md) |
| Issue #19：関数化と再利用 | [検証と集計の比較](composition-verification.md) |
| リリース前の統合 | [実装・配布の検証](release-verification.md) |
| Issue #18・#19 の再検証 | [13項目の対応と境界条件の修正](issue-18-19.md) |
