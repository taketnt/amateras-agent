# ディレクトリ別移植計画

[固定した上流版](https://github.com/NousResearch/hermes-agent/tree/572e0ff0d9e29b3c32c543b599c3516c99f78899) の直下39ディレクトリ。サブディレクトリは親の方針を継承し、個別の権利表示とサービス除外を優先する。進捗は [#1](https://github.com/taketnt/amateras-agent/issues/1) で追跡する。

| 移植元 | 状態 | 移植範囲と検証観点 |
|---|---|---|
| `.github/` | 再構築 | Rustの整形・lint・テストをCI化。上流の配布資格情報を移さない |
| `acp_adapter/` | 後続 | ACPの要求ID・キャンセルを標準入出力に対応付ける |
| `agent/` | 一部実装 | ターンとツール応答を実装。次に中断、圧縮、再試行 |
| `approval/` | 優先 | 副作用ごとに許可範囲と期限を照合し未判定なら拒否 |
| `apps/` | 保留 | デスクトップとインストーラはAPI安定後に再設計 |
| `assets/` | 除外 | ロゴ、ブランド、画像を転載しない |
| `bots/` | 後続 | 相手別配送と返信順をテスト。ホスト型中継を除外 |
| `browser/` | 後続 | 明示起動と隔離プロファイルに限定 |
| `contributors/` | 除外 | 旧プロジェクトの参加者情報を複製しない |
| `cron/` | 後続 | 再起動後の予定復元と重複発火防止 |
| `docker/` | 再構築 | Rustバイナリ専用の非root環境を設計 |
| `evals/` | 後続 | ローカル評価データで成功率と呼出回数を測定 |
| `gateway/` | 一部実装 | 名前空間解釈のみ。次にルーティングとスレッド分離 |
| `hermes_agent/` | 除外 | Pythonの互換importは対象外。公開型をRustで定義 |
| `hermes_cli/` | 一部実装 | chatは両版、profileは拡張版の検証用。対話、設定、履歴再開は後続 |
| `hermes_platform/` | 後続 | 利用可能な実行能力の宣言と解決を型で表現 |
| `hermes_sdk/` | 後続 | Rustの公開APIを固定しイベント順を検証 |
| `hermes_secret_port/` | 優先 | 明示的な秘密情報参照とログマスク。既存資格情報は自動読込しない |
| `locales/` | 後続 | メッセージIDと日英のフォールバックを検証 |
| `nix/` | 保留 | 再現可能なCargoビルドを先行 |
| `optional-skills/` | 保留 | 個別に権利・依存先・外部通信を審査 |
| `persistence/` | 一部実装 | 保存用キー解釈のみ。次にトランザクションと復旧 |
| `plugin-catalog/` | 除外 | 上流カタログや自動インストールを利用しない |
| `plugins/` | 保留 | 権限を限定したローカル拡張のみ個別検討 |
| `pm/` | 除外 | Python環境管理はCargoに置換 |
| `providers/` | 優先 | 標準入出力は独自実装。上流のプロバイダ定義は未移植。指定先以外へのフォールバック禁止 |
| `scripts/` | 再構築 | ビルドと検証に限定し上流の配布処理は移さない |
| `session_rules/` | 優先 | ターン境界、未完了判定、復元規則の順に検証 |
| `skills/` | 保留 | ローダーを先行し各スキル本文は個別審査 |
| `speech/` | 後続 | 明示選択した音声入出力の停止・再開を検証 |
| `terminal_backends/` | 後続 | 承認と隔離が整うまでプロセスを起動しない |
| `tests-js/` | 再構築 | UI導入時にプロトコルの契約テストを作成 |
| `tests/` | 一部実装 | Rustで独自に境界値と会話順を検証 |
| `tools/` | 一部実装 | todo_listの読取・置換・マージ。他ツールは未登録 |
| `tui_gateway/` | 後続 | イベントの順序と切断時の中断を検証 |
| `ui-tui/` | 後続 | Rust端末UIで履歴と承認を表示 |
| `utils/` | 優先 | 必要なパス制限と原子的書込のみ実装 |
| `web/` | 後続 | ローカルAPIの認証・権限境界確定後に設計 |
| `website/` | 除外 | 独自ドキュメントで代替 |

## ルートファイルと互換性

- run_agent.py、cli.py、tools/calls.py の責務を[ファイル単位で対応](UPSTREAM.md)させる。model_tools.py は旧名の互換窓口のため対象外。現段階では agent/conversation_loop.py の基本順序を実装。ストリーミング、並列実行、圧縮、課金、リトライは未実装。
- session_keys.py と persistence/core/keys.py では、空・短いキーの扱いが異なる。gateway は agent::x を default と解釈し、storage は拒否する。main~ は明示的な main を示す。
- tools/todo_tool.py の文字列フィールドを対象に、重複ID、順序、親の循環解消、変更時の版更新、256件・4000文字の上限を実装。非オブジェクトの項目は、置換時に原版ではプレースホルダーに変換し、拡張版では拒否する。マージ時は両版で拒否する。型の暗黙変換、エラー文面、履歴からの復元、圧縮後の再挿入は互換対象外または未実装。
- hermes_state.py と session_retention.py の永続化は次段階。まずセッション分離、クラッシュ復旧、削除範囲を検証する。
- hermes_cli/auth_nous.py、nous_account.py、nous_auth_keepalive.py、nous_billing.py、nous_subscription.py、proxy/adapters/nous_portal.py と同等の処理を全層で除外。上流の設定・トークン・OAuthクライアントID・自動更新・テレメトリを引き継がない。

## 変更時の確認

開発担当者とCodexは参照コミット、対象パス、個別ライセンス、通信先、入力と期待値、既知の差分をPRに記録する。新しい推論先は明示設定を必須とし、未設定・失敗時の外部通信がないことを検証する。新しいツールは権限と異常終了時の挙動をテストする。
