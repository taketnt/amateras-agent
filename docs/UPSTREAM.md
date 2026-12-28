# 上流変更の取り込み

[対応台帳](../dev/upstream.json) が基準コミットと移植済みファイルの正本。対象の相対パスとファイル名を維持し、拡張子を .py から .rs に変えて src/ 以下に置く。複数の上流ファイルを1ファイルにまとめない。部分実装は partial とし、対象の互換性を検証後に ported にする。

| Hermes Agent | Amateras Agent | 対応する責務 |
|---|---|---|
| agent/conversation_loop.py | src/agent/conversation_loop.rs | 会話ループ |
| cli.py | src/cli.rs | CLI入口 |
| persistence/core/keys.py | src/persistence/core/keys.rs | 保存用のキーと名前空間 |
| run_agent.py | src/run_agent.rs | エージェント状態とターン入口 |
| session_rules/turns.py | src/session_rules/turns.rs | 呼び出しID |
| session_rules/tool_call_entries.py | src/session_rules/tool_call_entries.rs | ツール引数の解釈 |
| session_rules/recovery.py | src/session_rules/recovery.rs | 履歴の照合 |
| session_rules/plain_batches.py | src/session_rules/plain_batches.rs | 結果の整合性 |
| session_rules/tool_result_order.py | src/session_rules/tool_result_order.rs | 結果の順序修復 |
| session_keys.py | src/session_keys.rs | Gateway用のキー |
| tools/calls.py | src/tools/calls.rs | ツール呼び出し |
| tools/todo_tool.py | src/tools/todo_tool.rs | タスク管理とスキーマ |

src/lib.rs はモジュール宣言と再公開のみ。src/native/stdio.rs は独自の標準入出力アダプター。新規の独自コードは上流由来のファイルと分離して例外リストで明示する。tests/ は独自の互換性試験。上流テストの転載は行わない。

## 差分の確認

開発用に Python 3.9 以上とGitを使う。Rust実行時には不要。比較には両コミットの存在するローカルGitリポジトリが必要。次の例は別途取得した上流の origin/main を対象とする。

```sh
python3 dev/upstream.py
python3 dev/test_upstream.py
python3 dev/upstream.py ../hermes-agent --ref origin/main > /tmp/amateras-changes.json
```

1. 引数なしでは対応の重複、パス違反、未登録・欠落を検査する。比較時は基準コミットの各Git blob IDも照合し、対象refをコミットに固定する。ツールはGit fetchや上流コードの実行、Rustへの自動適用を行わない。
2. changes の port は対応先のある変更、triage は未対応・除外・新規を含む要確認の変更。追加・更新・削除・改名を全パスで確認する。Gitが改名を認識できない場合は削除と追加の組を照合する。ライセンスや依存、関連テストの変更も確認する。
3. 対象の差分を git diff で読み、[ライセンス確認](LICENSE-REVIEW.md)とNous接続除外を適用する。MIT以外は採用前に確認する。必要な変更のみ対応するRustファイルへ移し、改名時は対応先も追従する。見送りと理由、未移植部分、テスト結果をPRに残す。
4. 未判断の差分が残る間は baseline を進めない。全件の判断後、baseline を対象SHAに、各 blob を git rev-parse TARGET_SHA:path/to/file.py の結果に更新する。対応表と実装を同じPRで更新し、対象SHAに対する再比較で空の changes、Rustテスト、差分検出テストを確認する。基準は確認済みの版を示し、完全互換を保証しない。

## 関数単位の拡張

対応する上流ファイルがある場合、独自変更は同じディレクトリの `<元のファイル名の拡張子を除いた部分>.patch.rs` に分ける。上流由来のファイルには原版の関数とコンパイル時の選択だけを置く。Rustの共通基盤、通信先の制約、権限の検査は両版で維持する。

| 原版 | 増分 | 切り替える関数 | 独自の動作 |
|---|---|---|---|
| [cli.rs](../src/cli.rs) | [cli.patch.rs](../src/cli.patch.rs) | run | profile、ヘルプ、版の表示 |
| [todo_tool.rs](../src/tools/todo_tool.rs) | [todo_tool.patch.rs](../src/tools/todo_tool.patch.rs) | prepare | オブジェクト以外のタスクを置換前に拒否 |

1. 変更する処理を関数に切り出し、原版を `関数名_original` とする。呼び出し側は共通名を使う。メソッドは必要な部分だけ関数に切り出す。
2. 原版側で次のように関数を選ぶ。モジュール宣言自体を条件付きにし、原版ではパッチファイルを読み込まない。複数の関数を変更する場合もモジュール宣言は1回とする。

```rust
#[cfg(feature = "extended")]
#[path = "todo_tool.patch.rs"]
mod patch;

#[cfg(feature = "extended")]
use patch::prepare;
#[cfg(not(feature = "extended"))]
use prepare_original as prepare;
```

3. 増分側に同じシグネチャの `pub(super) fn prepare` を定義する。共通処理を再利用する場合は `super::prepare_original` を呼ぶ。選択後の共通名を呼ぶと再帰するので避ける。
4. dev/upstream.json の該当行に patch と overrides を記録する。上流差分の patches に表示された増分も見直す。改名時は原版と増分を同時に変更し、READMEの対応表を更新する。
5. `python3 dev/upstream.py` で台帳と配置を検査し、`python3 dev/check_builds.py` で両版のテストとパッチなしビルドを確認する。後者は独立した一時ディレクトリを使い、作業中のファイルを変更しない。
