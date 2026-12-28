# 上流変更の取り込み

[対応台帳](../dev/upstream.json) が基準コミットと移植済みファイルの正本。対象の相対パスとファイル名を維持し、拡張子を .py から .rs に変えて src/ 以下に置く。複数の上流ファイルを1ファイルにまとめない。部分実装は partial とし、対象の互換性を検証後に ported にする。

| Hermes Agent | Amateras Agent | 対応する責務 |
|---|---|---|
| agent/conversation_loop.py | src/agent/conversation_loop.rs | 会話ループ |
| cli.py | src/cli.rs | CLI入口 |
| persistence/core/keys.py | src/persistence/core/keys.rs | 保存用のキーと名前空間 |
| run_agent.py | src/run_agent.rs | エージェント状態とターン入口 |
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
