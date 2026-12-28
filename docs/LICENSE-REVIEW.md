# ライセンス確認記録

対象は [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent/tree/572e0ff0d9e29b3c32c543b599c3516c99f78899)。ルートはMIT。個別の表示を優先する。上流の著作権・許諾・認証情報に関する注意は [原文](../notices/Hermes-Agent.txt) を保持する。

初回の参照範囲は run_agent.py、cli.py、tools/calls.py、 agent/conversation_loop.py、tools/todo_tool.py、session_keys.py、persistence/core/keys.py。別ライセンスの表示は当該7ファイルに見当たらず、MITに基づいてRustで実装した。上流のテストコード、プラグイン、フォント、依存パッケージは同梱しない。

追加確認した session_rules/ の turns.py、tool_call_entries.py、recovery.py、plain_batches.py、tool_result_order.py は、同じ基準版のディレクトリと5ファイルの本文に個別のライセンス・著作権表示が見当たらないためルートのMITを適用した。各blob IDは対応台帳に記録した。比較に使用した上流Pythonコードは配布物に含めず、Rustテストは独自に作成した。依存追加なし。

## 移植判断

- MITは権利者表示・許諾文を保持する。別の著作者の表示がある場合はその原文も必要。
- [Apache-2.0 §4](https://www.apache.org/licenses/LICENSE-2.0#redistribution) は条件付きで改変・再配布が可能。ライセンス全文、改変表示、関連する帰属表示と該当するNOTICEを保持する必要がある。MIT単独として転記しない。security-guidance の patterns.py はAnthropic由来。今回の採用は保留。
- [OFL 1.1](https://openfontlicense.org/open-font-license-official-text/) のフォントはコードと分離する。再配布時の表示、ライセンス維持、予約フォント名の条件を個別確認するまで同梱しない。
- MIT以外の採用候補は、出所・版・利用方法・再配布条件・代替手段を明記し、移植前にプロジェクト所有者へ確認する。権利不明のものも保留。外部サービスの利用権・商標・認証情報はコードと別に扱う。

## 上流の個別表示（すべて未採用）

39ディレクトリの再帰パス一覧からライセンス文書・帰属文書を確認し、コード検索で見つけたファイル内の宣言を追加した。全ファイル本文、外部リンク先、ロックファイル内の全依存の権利調査は未完了。未掲載は許可を意味しない。

| 表示のあるパス | 表示 |
|---|---|
| `apps/desktop/public/licenses/fonts/JetBrainsMono-OFL.txt` | OFL-1.1 |
| `apps/desktop/public/licenses/fonts/MonaSans-OFL.txt` | OFL-1.1 |
| `apps/desktop/public/licenses/fonts/NotoSansThai-OFL.txt` | OFL-1.1 |
| `apps/desktop/public/licenses/fonts/Oswald-OFL.txt` | OFL-1.1 |
| `apps/desktop/src/plugins/hermes-bots/LICENSE` | MIT |
| `apps/docs/public/fonts/inter-OFL.txt` | OFL-1.1 |
| `apps/docs/public/fonts/jetbrains-mono-OFL.txt` | OFL-1.1 |
| `optional-skills/creative/ai-presenter-video/LICENSE` | MIT |
| `optional-skills/creative/anatomy/LICENSE.txt` | MIT |
| `optional-skills/creative/auteur/LICENSE` | MIT |
| `optional-skills/creative/dream-loop/LICENSE.txt` | MIT |
| `optional-skills/creative/ip-as-logo/LICENSE` | MIT |
| `optional-skills/creative/mono-color/LICENSE.txt` | MIT |
| `optional-skills/creative/pixel-art/ATTRIBUTION.md` | MIT |
| `optional-skills/creative/system-atlas/LICENSE.txt` | MIT |
| `optional-skills/software-development/ast-grep/LICENSE` | MIT |
| `optional-skills/software-development/pr-lens/LICENSE.txt` | MIT |
| `optional-skills/web-development/scrollcraft/LICENSE.txt` | MIT |
| `plugin-catalog/atlas-sidecar-chrome.yaml` | Apache-2.0 |
| `plugin-catalog/atlas-sidecar-excel.yaml` | Apache-2.0 |
| `plugin-catalog/atlas-sidecar-libreoffice.yaml` | Apache-2.0 |
| `plugin-catalog/atlas-sidecar-powerpoint.yaml` | Apache-2.0 |
| `plugin-catalog/atlas-sidecar-word.yaml` | Apache-2.0 |
| `plugin-catalog/hermes-office-desktop.yaml` | Apache-2.0 |
| `plugins/hermes-achievements/LICENSE` | MIT |
| `plugins/security-guidance/LICENSE` | Apache-2.0 |
| `plugins/security-guidance/NOTICE` | Apache-2.0 |
| `scripts/releases/channel_page_assets/inter-OFL.txt` | OFL-1.1 |
| `scripts/whatsapp-bridge/PASSKEY-LICENSE` | MIT |
| `skills/creative/humanizer/LICENSE` | MIT |
| `skills/productivity/microsoft-office/LICENSE` | MIT |
| `skills/productivity/pdf/LICENSE` | MIT |
| `tests/agent/test_auxiliary_pool_error_context.py` | Apache-2.0 |
| `tests/agent/test_pool_reset_stale_writer.py` | Apache-2.0 |
| `tests/agent/test_pool_revert_after_cooldown.py` | Apache-2.0 |
| `tests/agent/test_pool_rotation_endpoint_veto.py` | Apache-2.0 |
| `tests/agent/test_restore_primary_pool_reselect.py` | Apache-2.0 |
| `web/public/fonts-terminal/JetBrainsMono-OFL.txt` | OFL-1.1 |

## Rust依存

今回のLinuxビルドで cargo tree に現れる serde_json、serde_core、itoa（MIT OR Apache-2.0）、memchr（Unlicense OR MIT）、zmij（MIT）はすべてMITを選択し notices/ に各原文を保存した。Cargo.lock には非アクティブな依存も含まれる。対象変更、機能追加、依存更新時は実際の依存木と各パッケージ内の表示を再確認する。
