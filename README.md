# Amateras Agent

**モデルの応答を入力し、ツールの実行と会話履歴の変化をローカルで検証できるRust製エージェントです。** 保存した応答を再生すれば、APIキーやモデルのダウンロードなしで同じ処理を繰り返せます。

[Hermes Agent](https://github.com/NousResearch/hermes-agent) の動作仕様を参照し、独立したGit履歴で開発しています。Nous Researchとの提携関係はありません。

**開発版 `0.1.0-dev`** · [機能対応表](#hermes-agentとの対応表) · [セッションの保存](#セッションを保存する) · [ライセンス](LICENSE)

## ビルドの選択

RustとCargo、システムのSQLite 3開発用ライブラリが必要です。Rust 1.85.0で動作を確認しています。初回ビルド時にCargoが依存パッケージを取得する場合があります。

既定は拡張版です。原版は、現時点でRustへ移植した範囲をパッチなしで実行します。両版とも標準入出力による `chat`、実行量の制限、Nousサービスの除外は共通です。

| ビルド | Cargoオプション | CLI | タスク一覧の置換時にオブジェクト以外の項目がある場合 |
|---|---|---|---|
| 原版（original） | `--no-default-features` | `gateway`、`chat`、`status`、`resume`、`stop`、`archive`、`unarchive`、`pin`、`unpin` | 上流に合わせて該当項目を `(invalid item)` に置換 |
| 拡張版（extended） | `--features extended` | 原版の全機能、`profile`、`step`、`check-write` | 更新全体を拒否し、変更前の状態を保持 |

次のコマンドで出力先を分けると、両版を同時に保持できます。

```sh
cargo build --locked --release --no-default-features --target-dir target/original
cargo build --locked --release --features extended --target-dir target/extended
target/original/release/amateras --version
target/extended/release/amateras --version
```

拡張版だけが [cli.patch.rs](cli.patch.rs) の `run` と [todo_tool.patch.rs](tools/todo_tool.patch.rs) の `prepare`、[patterns.patch.rs](plugins/security-guidance/patterns.patch.rs) の `check` を読み込みます。

## 最初の1ターンを試す

リポジトリのルートで実行します。

```sh
cargo run --locked -- chat Review < examples/replies.jsonl
```

[サンプル](examples/replies.jsonl)にはモデルの応答が2件入っています。最初の応答で `todo_list` が「Review」を作業中として登録します。次に、実行結果を含む会話履歴が標準出力に現れます。2件目の応答を読み込むと、最後に次の行を出力して終了します。

```json
{"answer":"Review started."}
```

この回答文はサンプルに含まれています。通常の `chat` は呼び出し側が推論結果を渡します。

### インストール済みの公式CLIを使う（実験機能）

両ビルドに標準搭載しています。本人専用の信頼できる環境で、公式の `claude` がPATH上にあり、本人がログイン済みの場合のみ使用してください。次の指定でプロンプトが外部に送信され、本人の利用枠を消費します。追加利用料金の有無は契約と設定に依存します。

```sh
amateras chat --provider claude-subscription-directsdk-experimental "こんにちは"
```

`claude auth status` で `loggedIn=true` と `authMethod=claude.ai` を確認します。契約種別や残量を保証するものではありません。単発テキスト専用です。Amaterasは公式CLIと標準入出力で連携し、HTTP通信や認証ヘッダーを中継しません。CLI内部の追加生成や再送により、1回の呼び出しで複数回の通信が発生する場合があります。共有サーバーでの代理利用、認証情報の受け渡し、別プロバイダーへの自動切替は扱いません。公式CLI本体は同梱しません。

### セッションキーを調べる（拡張版）

`profile` は、同じキーをGatewayと保存処理がそれぞれどう解釈するかを表示します。

```sh
cargo run --locked -- profile 'agent::dm'
```

```json
{"gateway":"default","storage":null}
```

この例では、空の名前空間をGatewayは既定のプロファイルとして扱い、保存処理はプロファイルを特定できません。両者の違いは移植元の仕様に合わせています。

## ローカルGateway

両版の `amateras gateway PORT` は 127.0.0.1 のみで待ち受けます。単一利用者向けの接続検証用です。外部へ公開しないでください。空白を含まない印字可能なASCIIの秘密値を `AMATERAS_API_SERVER_KEY` に設定してください。全リクエストでBearer認証が必要です。

端末1で固定のモデル応答を使って起動します。標準出力にモデルへの要求が表示されるため、機密情報を入力しないでください。

```sh
cargo run --locked -- gateway 8787 < examples/replies.jsonl
```

端末2でも同じキーを環境変数に設定します。次の例は入力を送って受け付けた実行IDを表示します。

```sh
curl -sS http://127.0.0.1:8787/v1/runs \
  -H "Authorization: Bearer $AMATERAS_API_SERVER_KEY" \
  -H 'Content-Type: application/json' -H 'Idempotency-Key: example-1' \
  -d '{"input":"Review"}'
```

- POST は非空文字列の input のみを受け付けます。本文は64 KiBまで。同じキーと同じ入力なら同じrun_idを返し、入力が異なると409になります。
- GET /v1/runs/{run_id} は実行状態と完了時の output を返します。GET /v1/runs/{run_id}/events は現在の承認要求または終了イベントをSSEで1件返します。IDは0から始まり、承認要求が解決するたびに増えます。過去の要求は再配信しません。10秒で未完了ならコメントを返して閉じます。必要なら再接続してください。Last-Event-ID または last_seq で既読イベントを除外できます。
- モデルとの通信は標準入出力です。固定応答の例は1回分です。実行ごとに新しい会話を開始します。同時実行は1件（実行中の別要求は429）。同一ホームで起動できるGatewayは1プロセスです。
- `AMATERAS_HOME`（既定は `~/.amateras`）の `runs_idempotency.db` に実行状態・出力・再送判定キーを平文で保存します。要求本文と認証キーはハッシュ値で照合します。出力に機密情報が含まれる場合があります。自動削除は未対応です。
- 同じBearerキーとIdempotency-Keyを使うと再起動後も同じ実行を参照できます。停止時に未確定の実行は interrupted になり、自動再実行しません。認証キーを変更すると別の実行範囲になります。キーなしの再送は新規実行です。
- 複数利用者、TLS、セッション継続、停止、生成中のテキスト配信は未対応です。

### Gatewayからツール操作を承認する

起動時にローカルでポリシーを設定します。次の例はタスク操作を毎回確認し、回答時に承認を記憶する選択肢を表示します。

```sh
export AMATERAS_TOOL_POLICY='{"todo_list":"ask"}'
export AMATERAS_REMEMBER_APPROVALS=1
amateras gateway 8080
```

ポリシー未設定時は従来どおり確認せず実行します。形式や判定値が不正な場合は起動しません。HTTPの要求本文でポリシーを変更することはできません。単一のBearerキーの所有者が実行と承認の両方を行えるため、キーをモデルや他の利用者に渡さないでください。

1. `GET /v1/runs/{run_id}` の状態が `waiting_for_approval` になったら、`approval` の操作概要と `choices` を確認します。SSEでは `approval.request` が届きます。タスク本文は承認通知に含めません。
2. 同じBearerキーで `POST /v1/runs/{run_id}/approval` に `{"request_id":"受け取ったID","choice":"once"}` を送ります。選択肢は今回のみ許可する `once`、同一Runで同じ引数の操作を許可する `session`、今回拒否する `deny` です。永続記憶を有効にした場合のみ `always` も選べます。
3. 回答を受け付けるとHTTP 200と `resolved: 1` が返ります。ツール実行結果は別途処理されます。回答済み・期限切れ・別要求のIDは409、IDの欠落や無効な選択は400です。120秒以内に回答がない場合はその操作を拒否します。拒否後もモデルが回答を返せるため、Runの完了は操作の成功を保証しません。

永続記憶は既定で無効です。有効時は `AMATERAS_HOME` 内の `tool_approvals.db` にダイジェストを保存し、同じBearerキー・ツール・引数の組で再利用します。明示的な `deny` が優先されます。`AMATERAS_REMEMBER_APPROVALS=0` で再起動すると既存の承認も参照しません。保存した承認の個別取消APIは未対応です。

## セッションを保存する

通常の `chat` はメモリ内で動作します。両版とも `--session ID` を付けると、会話履歴、タスク、タスクの版番号をSQLiteに保存します。同じIDで次のターンを開始すると、前の履歴を読み込みます。

```sh
cargo run --locked -- chat --session review-1 Review < examples/replies.jsonl
cargo run --locked -- status review-1
```

- 保存先は既定で `~/.amateras/state.db` です。`AMATERAS_HOME` にディレクトリを指定すると、その配下の `state.db` を使います。`~/.hermes` や `HERMES_HOME` を自動参照しません。
- Amateras専用のデータベースです。履歴とタスクは平文で保存されます。信頼できる専用ディレクトリを使い、既存のHermesデータベースを指定しないでください。
- `status ID` は保存状態、回答のみ再開できるかを表す `eligible`、判定理由 `reason` を表示します。通常の回答まで完了すると `already_answered` になります。

### 保存済みセッションを管理する

初回アクセス時にAmaterasの旧DB（v1・v2）をv3へ自動更新します。候補の確認でも更新されます。旧バイナリはv3を開けないため、旧版に戻す場合に備えて、全プロセスを終了してからDBをバックアップしてください。

- 保存済み履歴の読み込み上限は既定で10,000件です。ユーザー入力、応答、ツール結果をそれぞれ1件と数えます。超過時は履歴を切り詰めずに読み込みを拒否します。`AMATERAS_MAX_RESUME_MESSAGES` に正の整数を指定すると上限を変更できます。保存件数やバイト数には制限を設けません。
- `stop ID` は入力保存後（`input`）または結果保存後（`results`）のターンを中断済みにします。実行中の処理を強制終了する機能はありません。中断後は同じIDで再開できません。作業結果を確認し、新しいIDで続けてください。
- `archive 30` は最終更新から30日を超えた完了済みIDを表示します。`archive 30 --apply` は実行時に条件を再評価し、該当IDを非表示にします。日数は正の整数です。旧DBの更新日時不明の履歴は次の保存まで対象外です。
- 手動で非表示にした場合は同じIDを開けません。`unarchive ID` で履歴とタスクを再び利用でき、保持期間の起点も更新されます。自動削除やディスク容量の解放は行いません。
- `pin ID` で固定した会話は手動・自動の両方のアーカイブから除外されます。`unpin ID` で固定を解除できます。

拡張版で `AMATERAS_AUTO_ARCHIVE_DAYS=30` のように正の整数を設定すると、`chat --session` の正常終了後に、指定日数を超えた完了済みの会話を自動で非表示にします。既定では無効です。対象が0件でも同じDBでは24時間待ちます。常駐プロセスは起動しません。整理時のエラーは標準エラーに出力し、回答は保持します。

自動で非表示になった会話は、両版とも `chat --session ID PROMPT` で復元できます。拡張版の `step` でも復元できます。`status` は非表示の会話を復元しません。

### ツールを再実行せずに回答を再開する

拡張版の `step` はモデル応答を1件だけ読み、ツール結果の保存後に停止できます。次の例では、1件目の応答でタスクを登録し、別のプロセスで2件目の回答だけを読み込みます。

```sh
head -n 1 examples/replies.jsonl | cargo run --locked -- step demo-1 Review
cargo run --locked -- status demo-1
tail -n 1 examples/replies.jsonl | cargo run --locked -- resume demo-1
```

`resume` は両版で利用できます。対象は直列の各呼び出しに対して対応する結果が保存され、次の回答処理がまだ始まっていないターンです。モデルには空のツール一覧を渡し、新しいツール呼び出しを含む応答は拒否します。

呼び出し結果の欠落、中断、タイムアウト、結果不明、並列呼び出し、回答開始済みの場合は再開しません。すでに回答を要求した後で入力が途切れた場合も同様です。最初のユーザー入力だけが保存された場合は、同じIDと同じプロンプトで `chat --session` を再試行できます。結果が不明な作業は実行先で状態を確認してください。

## ツールの実行権限（Rust API）

`Agent.approvals` または `Session::approvals_mut()` に、呼び出し元が用意した `Gate` を設定します。下記は更新に確認を求め、マージ更新を拒否する例です。承認画面がない場合は確認が必要な処理を止めます。

```rust
use amateras_agent::{Agent, approval::tool_policy::Policy};
use serde_json::json;

let mut agent = Agent::default();
agent.approvals.policy = Policy::parse(&json!({
    "todo_list": "ask",
    "todo_list(merge=true)": "deny"
})).expect("invalid policy");
```

- `deny`、`ask`、`allow` の順に優先します。未設定・一致なしの場合はこの検査を通過します。無効な設定はエラーとして扱い、既定値で続行しないでください。ツール名と引数値は完全一致と末尾の `*` による前方一致に対応します。省略した引数は空として判定します。
- `Gate::new(policy, callback)` にモデルから独立した人間用の承認処理を渡します。コールバックはツール名、最終引数、永続化の可否を受け取り、`Choice::Once`、`Session`、`Always`、`Deny` のいずれかを返します。引数に秘密情報が含まれ得るため、表示時にはマスクしてください。
- セッション承認は同じGateが生きている間のみ有効です。セッションごとに作成し、再オープン時は実行前にポリシーを再設定してください。`with_storage` にアクセス制限した専用SQLite接続、テナント、利用者、接続先の識別子を渡した場合のみ永続承認できます。承認DBには識別子・ツール名・引数をまとめたダイジェストを保存します。`revoke` で該当する承認を取り消せます。
- 現在の適用範囲はエージェントの `todo_list`（別名 `todo`）実行です。`handle_function_call` の第1引数は `&mut Agent` になりました。低レベルの `TodoStore::call` 直接呼び出し、MCP接続、CLI・Gatewayの確認画面、設定ファイルの自動読込は対象に含まれません。

### チャットでの承認者判定（Rust API）

`gateway::approval_actor` は、接続元で認証済みの送信者が承認要求に回答できるか判定します。チャットアダプターが検証済みのプラットフォーム、ワークスペース、会話ID、DM・グループの種別から `Scope` を作り、送信者IDを `Scope::sender` に渡します。モデルが生成したツール引数やメッセージ本文から送信者を決めないでください。

- `Authority::requester_only` は依頼者に限定します。現在のHTTP GatewayはBearer認証済みの単一操作者にこの方式を適用します。同一のキーを使う複数人を区別できません。
- `Authority::new` は承認者設定とチャット別のコマンド権限を読み取ります。`approvers` を省略すると、既定では参加を許可された全員がコマンド権限の範囲内で回答できます。空の配列を指定すると依頼者と管理者、IDの配列を指定するとさらに指定した人が回答できます。
- `approvers_only: true` の場合、許可できるのは明示した承認者と管理者です。参加を許可されたメンバーは拒否できます。別のワークスペースや会話からの回答は受け付けません。
- `Authority::may_answer` の最終引数には送信者の参加許可判定を渡します。このAPIは送信元の本人確認を行いません。Slackなどの実チャットとの連携は未対応です。

## 書き込み前の検査

両版の `security_guidance::guarded_write` は保存予定の全文をローカルで検査します。既定の `Warn` は検査結果を添えて保存処理を呼びます。`Block` は検出時と検査不能時（256 KiB超過、非UTF-8、NULを含む入力）に保存処理を呼びません。呼び出し側がパスの認可と更新競合の確認を担当します。現時点でファイル編集ツールや外部プロセスの書き込みには適用されません。

拡張版で次の例を実行すると、ファイルを作成せずに標準入力を検査できます。

```sh
printf '%s\n' 'permissions: write-all' | amateras check-write .github/workflows/build.yml
```

検査結果はJSONで、件数と先頭32件までのルールID・行番号・対処案を返します。例では検出により終了コード1になります。検査不能や入力エラーも1、検出なしは0です。行単位の簡易検査のため、複数行に分かれた記述の見落としや文字列中の例への誤検出があります。

## Hermes Agentとの対応表

参照元は [Hermes Agent 1.0.6 のパッケージ定義](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/pyproject.toml) を含むコミット [`572e0ff0d9e2`](https://github.com/NousResearch/hermes-agent/tree/572e0ff0d9e29b3c32c543b599c3516c99f78899) です。**元バージョンは移植時に参照した版**を示します。互換性の確認範囲は各行に記載しています。

機能名からRust実装へ、移植元から参照時点のPythonソースへ移動できます。

| 機能 | 移植元 | 元バージョン | 対応状況 | 対応範囲・差分 |
|---|---|---|---|---|
| [Gateway HTTP](gateway/platforms/api_server.rs) | [`gateway/platforms/api_server.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server.py) | 1.0.6 | 一部対応 | ローカルHTTP、単一のBearerキー、承認回答、承認要求と終了イベントのSSE |
| [Gateway再送判定](gateway/platforms/api_server_run_idempotency.rs) | [`gateway/platforms/api_server_run_idempotency.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_run_idempotency.py) | 1.0.6 | 一部対応 | SQLiteで実行前に予約。単一プロセス・自動削除なし |
| [Gateway Runs](gateway/platforms/api_server_runs.rs) | [`gateway/platforms/api_server_runs.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_runs.py) | 1.0.6 | 一部対応 | テキスト入力、HTTP 202の応答形式、終了状態の判定。実行ID照会と再起動後の重複排除に対応 |
| [外部CLI経由の推論](claude-subscription-directsdk/directsdk.rs) | [directsdk.py](https://github.com/NousResearch/hermes-official-plugins/blob/1b6b4148f3c6d11617caa9bca7b5ad634cba7df6/claude-subscription-directsdk/directsdk.py) · [MIT](notices/Claude-Subscription-DirectSDK.txt) | 0.5.12 | 一部対応 | 明示選択・単発のstream-json入出力。HTTP中継は対象外。履歴再送、ツール連携は未対応 |
| [エージェントの状態](run_agent.rs) | [`run_agent.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/run_agent.py) | 1.0.6 | 一部対応 | 通常はメモリ内で保持。セッションIDを指定すると履歴とタスクを保存 |
| [会話ループ](agent/conversation_loop.rs) | [`agent/conversation_loop.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_loop.py) | 1.0.6 | 一部対応 | ツールを順番に実行し、結果を次の要求に含める。並列実行・再試行・履歴圧縮は未対応 |
| [コマンドライン](cli.rs) | [`cli.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cli.py) | 1.0.6 | 一部対応 | 両版で会話・復旧・固定・手動整理、拡張版で `profile`、`step`、`check-write`、環境変数による自動整理を提供。対話シェルやセットアップ機能は未対応 |
| [操作別ポリシー](approval/tool_policy.rs) | [approval/tool_policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/tool_policy.py) | 1.0.6 | 一部対応 | 最終引数による判定。複雑なglobや宛先文字列の分解は未対応 |
| [承認者の判定](gateway/approval_actor.rs) | [gateway/approval_actor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/approval_actor.py) | 1.0.6 | 一部対応 | 依頼者・指定承認者・管理者の照合。会話の範囲を確認。ボタンやリアクションの受信は未対応 |
| [cron/__init__](cron/__init__.rs) | [cron/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/__init__.py) | 1.0.6 | 一部対応 | 定期実行の公開API。CronStoreでの保存とLocalRuntimeでの期限走査・単回実行 |
| [cron/blueprint_catalog](cron/blueprint_catalog.rs) | [cron/blueprint_catalog.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/blueprint_catalog.py) | 1.0.6 | 一部対応 | 定期処理のテンプレート16件と入力値を検査。上流スキルの自動割当は行わない |
| [cron/blueprint_plugins](cron/blueprint_plugins.rs) | [cron/blueprint_plugins.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/blueprint_plugins.py) | 1.0.6 | 一部対応 | 明示登録されたテンプレートを解決。プラグイン探索は未対応 |
| [cron/bot_chat_legacy](cron/bot_chat_legacy.rs) | [cron/bot_chat_legacy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/bot_chat_legacy.py) | 1.0.6 | 一部対応 | 既存配信記録の結果判定、再試行、受領確認。ライブ転送と保存は未接続 |
| [cron/cancellation](cron/cancellation.rs) | [cron/cancellation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/cancellation.py) | 1.0.6 | 一部対応 | 実行ID単位の取消、理由の保存、ジョブと履歴への反映。同期プロバイダー呼出中の取消は応答後に検知 |
| [cron/constants](cron/constants.rs) | [cron/constants.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/constants.py) | 1.0.6 | 対応 | 実行権の有効期間、時刻の許容差、定期ジョブの判定 |
| [cron/delivery_outcome](cron/delivery_outcome.rs) | [cron/delivery_outcome.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/delivery_outcome.py) | 1.0.6 | 一部対応 | 実行履歴と配信結果を照合し、結果不明時の再送を抑止。障害通知の保存は呼び出し側で指定 |
| [cron/delivery_queue](cron/delivery_queue.rs) | [cron/delivery_queue.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/delivery_queue.py) | 1.0.6 | 一部対応 | SQLite配信待ち行列、所有権、回収、重複抑止。常駐処理との接続は未対応 |
| [cron/dispatch_hold](cron/dispatch_hold.rs) | [cron/dispatch_hold.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/dispatch_hold.py) | 1.0.6 | 一部対応 | 配信保留の記録と猶予時間の調整。プロファイル列挙は呼び出し側で指定 |
| [cron/env_settings](cron/env_settings.rs) | [cron/env_settings.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/env_settings.py) | 1.0.6 | 一部対応 | プロファイル別設定の取得。プロファイル値は呼び出し側から供給 |
| [cron/execution_identity](cron/execution_identity.rs) | [cron/execution_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/execution_identity.py) | 1.0.6 | 一部対応 | 同期ワーカーの実行情報をホームごとに分離。委譲先への継承を抑止。非同期タスクは未対応 |
| [cron/executions](cron/executions.rs) | [cron/executions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/executions.py) | 1.0.6 | 一部対応 | SQLite実行履歴、未開始の投入失敗、引き継ぎ、進捗、結果の確定・復旧と履歴整理。プロセス開始時刻の照合はLinuxのみ |
| [cron/extra_fire](cron/extra_fire.rs) | [cron/extra_fire.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/extra_fire.py) | 1.0.6 | 一部対応 | 手動実行の予約・確保、元の予定への復帰と実行回数の維持。手動起動のCLIは未対応 |
| [cron/fire_claim_loss](cron/fire_claim_loss.rs) | [cron/fire_claim_loss.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/fire_claim_loss.py) | 1.0.6 | 一部対応 | 実行権の引き継ぎと所有者変更後の結果破棄。ジョブ保存と障害通知は外部から指定 |
| [cron/inbox](cron/inbox.rs) | [cron/inbox.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/inbox.py) | 1.0.6 | 一部対応 | 受信セッションと実行IDを照合。保存先は呼び出し側で指定 |
| [cron/incidents](cron/incidents.rs) | [cron/incidents.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/incidents.py) | 1.0.6 | 一部対応 | 障害の集約、再通知・復旧と配信失敗をSQLiteに記録。常駐処理は未接続 |
| [cron/job_args](cron/job_args.rs) | [cron/job_args.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/job_args.py) | 1.0.6 | 一部対応 | ジョブの引数検証と更新値の組み立て。設定の読み出しは呼び出し側で指定 |
| [cron/job_definition](cron/job_definition.rs) | [cron/job_definition.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/job_definition.py) | 1.0.6 | 一部対応 | 一時停止した下書きの重複判定と定義変更。CronStoreの排他保存に対応。JSON正規化は外部指定 |
| [cron/jobs](cron/jobs.rs) | [cron/jobs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs.py) | 1.0.6 | 一部対応 | ジョブの作成・変更・保存、期限走査、実行権の取得と更新、未開始時の予約復元、単発ジョブの再設定と出力保管。特殊cron式の一部は未対応 |
| [cron/jobs_error_text](cron/jobs_error_text.rs) | [cron/jobs_error_text.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs_error_text.py) | 1.0.6 | 一部対応 | 保存前のエラー秘匿と文字数制限。秘匿処理の未登録時は本文を保存しない |
| [cron/jobs_invariants](cron/jobs_invariants.rs) | [cron/jobs_invariants.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs_invariants.py) | 1.0.6 | 一部対応 | ジョブ状態の整合性検査。保存処理との接続は未対応 |
| [cron/jobs_model_pin](cron/jobs_model_pin.rs) | [cron/jobs_model_pin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs_model_pin.py) | 1.0.6 | 一部対応 | モデル固定設定を処理。プロバイダー解決は呼び出し側で指定 |
| [cron/jobs_normalize](cron/jobs_normalize.rs) | [cron/jobs_normalize.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs_normalize.py) | 1.0.6 | 一部対応 | ジョブ入力と参照元の正規化。上位の設定処理は未接続 |
| [cron/jobs_oneshot_diagnostics](cron/jobs_oneshot_diagnostics.rs) | [cron/jobs_oneshot_diagnostics.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs_oneshot_diagnostics.py) | 1.0.6 | 一部対応 | 単発ジョブの診断。履歴の照合に必要な情報は呼び出し側から供給 |
| [cron/jobs_time](cron/jobs_time.rs) | [cron/jobs_time.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs_time.py) | 1.0.6 | 一部対応 | 猶予時間、実行時刻の分散、IANA時刻変換と夏時間終了時の重複時刻。OSのTZif明示遷移に限定 |
| [cron/jobs_tristate](cron/jobs_tristate.rs) | [cron/jobs_tristate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/jobs_tristate.py) | 1.0.6 | 対応 | 遅延分の実行と応答整形の設定で真・偽・継承を区別 |
| [cron/lifecycle_guard](cron/lifecycle_guard.rs) | [cron/lifecycle_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/lifecycle_guard.py) | 1.0.6 | 一部対応 | Gateway停止・再起動の事前検査。ローカルの単純なコマンドが対象で、シェル全構文の検査は未対応 |
| [cron/missed_runs](cron/missed_runs.rs) | [cron/missed_runs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/missed_runs.py) | 1.0.6 | 一部対応 | 未実行分の繰り越し、期限切れ単発ジョブの診断と履歴更新。外部メトリクスの送信は省略 |
| [cron/monitor](cron/monitor.rs) | [cron/monitor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/monitor.py) | 1.0.6 | 一部対応 | 出力の変化検知、差分、実行権と基準値の照合。差分は単一区間。取得・保存先は外部から指定 |
| [cron/notepad](cron/notepad.rs) | [cron/notepad.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/notepad.py) | 1.0.6 | 一部対応 | SQLiteのジョブ別メモと容量制限。ツール呼び出しは未接続 |
| [cron/occurrences](cron/occurrences.rs) | [cron/occurrences.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/occurrences.py) | 1.0.6 | 一部対応 | 予定時刻の統一とSQLiteでの実行済み判定。日付形式の一部に制約あり |
| [cron/plugin_api](cron/plugin_api.rs) | [cron/plugin_api.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/plugin_api.py) | 1.0.6 | 一部対応 | 定期処理プラグインの登録と呼び出し。実行環境は外部から指定 |
| [cron/prompt_scan](cron/prompt_scan.rs) | [cron/prompt_scan.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/prompt_scan.py) | 1.0.6 | 一部対応 | 定期処理の指示文と不可視文字の検査。上流の一部パターンは未対応 |
| [cron/quota_hold](cron/quota_hold.rs) | [cron/quota_hold.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/quota_hold.py) | 1.0.6 | 一部対応 | 利用制限の待機時間抽出、通知と復帰判定。認証エラー分類と次回予定の計算は外部から指定 |
| [cron/routine_offer](cron/routine_offer.rs) | [cron/routine_offer.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/routine_offer.py) | 1.0.6 | 一部対応 | 定期処理の提案生成。自動推論は行わない |
| [cron/scheduler](cron/scheduler.rs) | [cron/scheduler.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler.py) | 1.0.6 | 一部対応 | 指定ジョブの期限判定、実行、履歴更新、障害記録。常駐運転と外部アダプターの自動起動は未対応 |
| [cron/scheduler_adoption](cron/scheduler_adoption.rs) | [cron/scheduler_adoption.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_adoption.py) | 1.0.6 | 対応 | SQLite競合時の待機と再試行、ワーカー終了時の引き継ぎ確認 |
| [cron/scheduler_authority](cron/scheduler_authority.rs) | [cron/scheduler_authority.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_authority.py) | 1.0.6 | 一部対応 | 要求IDと受理記録、実行先・再起動判定。Gateway送信は未接続 |
| [cron/scheduler_bookkeeping](cron/scheduler_bookkeeping.rs) | [cron/scheduler_bookkeeping.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_bookkeeping.py) | 1.0.6 | 一部対応 | ジョブと実行台帳の完了処理、配信待ちの確定、復旧と障害記録。別経路での通知は未接続 |
| [cron/scheduler_delivery](cron/scheduler_delivery.rs) | [cron/scheduler_delivery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_delivery.py) | 1.0.6 | 一部対応 | 配信先の決定と配信用のジョブ情報抽出。送信先アダプターは未接続 |
| [cron/scheduler_delivery_media](cron/scheduler_delivery_media.rs) | [cron/scheduler_delivery_media.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_delivery_media.py) | 1.0.6 | 一部対応 | 配信メディアの分類。添付ファイルの保持処理は呼び出し側で指定 |
| [cron/scheduler_delivery_origin](cron/scheduler_delivery_origin.rs) | [cron/scheduler_delivery_origin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_delivery_origin.py) | 1.0.6 | 一部対応 | 配信元情報を設定。アダプターとは未接続 |
| [cron/scheduler_delivery_room](cron/scheduler_delivery_room.rs) | [cron/scheduler_delivery_room.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_delivery_room.py) | 1.0.6 | 一部対応 | ルーム指定の解析と優先順位。ルームの永続化は未接続 |
| [cron/scheduler_delivery_standalone](cron/scheduler_delivery_standalone.rs) | [cron/scheduler_delivery_standalone.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_delivery_standalone.py) | 1.0.6 | 一部対応 | 単独配信の処理。採用経路に限定し、外部サービスへの送信は未接続 |
| [cron/scheduler_delivery_unloaded](cron/scheduler_delivery_unloaded.rs) | [cron/scheduler_delivery_unloaded.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_delivery_unloaded.py) | 1.0.6 | 一部対応 | 対象プラットフォームの未ロード判定。登録情報は外部から指定 |
| [cron/scheduler_detached_worker](cron/scheduler_detached_worker.rs) | [cron/scheduler_detached_worker.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_detached_worker.py) | 1.0.6 | 一部対応 | 遅延ワーカーの終了後にセッションとエージェントを解放。実運転との接続は未対応 |
| [cron/scheduler_diagnostics](cron/scheduler_diagnostics.rs) | [cron/scheduler_diagnostics.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_diagnostics.py) | 1.0.6 | 一部対応 | エラーの因果関係とワーカー標準エラーの末尾を整形。秘匿関数は外部から指定 |
| [cron/scheduler_failure_copy](cron/scheduler_failure_copy.rs) | [cron/scheduler_failure_copy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_failure_copy.py) | 1.0.6 | 一部対応 | 失敗時の通知文の組み立て。配信は未接続 |
| [cron/scheduler_gateway_gate](cron/scheduler_gateway_gate.rs) | [cron/scheduler_gateway_gate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_gateway_gate.py) | 1.0.6 | 一部対応 | Gateway停止中の実行抑止。疎通確認とジョブ保存を呼び出し側で指定 |
| [cron/scheduler_liveness](cron/scheduler_liveness.rs) | [cron/scheduler_liveness.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_liveness.py) | 1.0.6 | 一部対応 | 無操作時間と進捗の監視。活動情報は呼び出し側で指定 |
| [cron/scheduler_ownership](cron/scheduler_ownership.rs) | [cron/scheduler_ownership.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_ownership.py) | 1.0.6 | 一部対応 | スケジューラーの登録と所有判定。常駐プロセスへの接続は未対応 |
| [cron/scheduler_preflight](cron/scheduler_preflight.rs) | [cron/scheduler_preflight.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_preflight.py) | 1.0.6 | 一部対応 | 設定、スキル、配信先の事前検査。認証と実接続は未対応 |
| [cron/scheduler_pregate](cron/scheduler_pregate.rs) | [cron/scheduler_pregate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_pregate.py) | 1.0.6 | 一部対応 | 実行前の条件判定と要求照合。結果不明時の再照合は未対応 |
| [cron/scheduler_prompt](cron/scheduler_prompt.rs) | [cron/scheduler_prompt.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_prompt.py) | 1.0.6 | 一部対応 | 指示文と履歴の組み立て。スキル実行は未接続 |
| [cron/scheduler_provider](cron/scheduler_provider.rs) | [cron/scheduler_provider.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_provider.py) | 1.0.6 | 一部対応 | 実行対象とスケジューラーの管理。常駐処理は未接続 |
| [cron/scheduler_script](cron/scheduler_script.rs) | [cron/scheduler_script.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_script.py) | 1.0.6 | 一部対応 | 実行時間の設定、プロファイル配下のパス検査と事前読取。スクリプト起動・停止は未接続 |
| [cron/scheduler_session_cleanup](cron/scheduler_session_cleanup.rs) | [cron/scheduler_session_cleanup.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_session_cleanup.py) | 1.0.6 | 一部対応 | セッションの後処理。保存先との接続は未対応 |
| [cron/scheduler_thread](cron/scheduler_thread.rs) | [cron/scheduler_thread.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_thread.py) | 1.0.6 | 一部対応 | スケジューラーのスレッド監視。常駐起動は未対応 |
| [cron/scheduler_tick](cron/scheduler_tick.rs) | [cron/scheduler_tick.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_tick.py) | 1.0.6 | 一部対応 | 定期実行の処理順とエラー処理。実行環境は呼び出し側で指定 |
| [cron/scheduler_turn_verdict](cron/scheduler_turn_verdict.rs) | [cron/scheduler_turn_verdict.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_turn_verdict.py) | 1.0.6 | 対応 | 明示的な失敗と全ツール拒否を区別し、失敗理由を抽出 |
| [cron/scheduler_worker_env](cron/scheduler_worker_env.rs) | [cron/scheduler_worker_env.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_worker_env.py) | 1.0.6 | 一部対応 | 明示指定されたPythonスクリプト用の検索パスを固定・絶対化。仮想環境の探索は呼び出し側で指定 |
| [cron/scheduler_worker_failure](cron/scheduler_worker_failure.rs) | [cron/scheduler_worker_failure.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_worker_failure.py) | 1.0.6 | 一部対応 | ワーカー終了理由と結果不明の記録。保存先は外部から指定 |
| [cron/scheduler_worktree_maintenance](cron/scheduler_worktree_maintenance.rs) | [cron/scheduler_worktree_maintenance.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scheduler_worktree_maintenance.py) | 1.0.6 | 一部対応 | 同時清掃の抑止とリポジトリ別の実行間隔管理。対象検出と削除処理は呼び出し側で指定 |
| [cron/script_reader](cron/script_reader.rs) | [cron/script_reader.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/script_reader.py) | 1.0.6 | 一部対応 | バイナリ識別、特殊ファイル・クラウド領域・サイズ超過の拒否。独立プロセスでの読取は未対応 |
| [cron/scripts/classify_items](cron/scripts/classify_items.rs) | [cron/scripts/classify_items.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/scripts/classify_items.py) | 1.0.6 | 一部対応 | 重要度の採点結果を検証し閾値以上を抽出。モデル呼び出しは明示指定、CLIは未接続 |
| [cron/session_notes](cron/session_notes.rs) | [cron/session_notes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/session_notes.py) | 1.0.6 | 一部対応 | セッション別のメモと取り消し履歴を保存。排他制御は外部から指定 |
| [cron/skill_blueprints](cron/skill_blueprints.rs) | [cron/skill_blueprints.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/skill_blueprints.py) | 1.0.6 | 一部対応 | ローカルのスキル定義からテンプレートを取得。YAML読取は呼び出し側で指定 |
| [cron/store_health](cron/store_health.rs) | [cron/store_health.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/store_health.py) | 1.0.6 | 一部対応 | 保存先の書き込み確認、障害復帰と再試行抑止。空き容量の取得は外部から指定 |
| [cron/suggestion_catalog](cron/suggestion_catalog.rs) | [cron/suggestion_catalog.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/suggestion_catalog.py) | 1.0.6 | 一部対応 | 定期処理の提案4件。自動登録は未対応 |
| [cron/suggestions](cron/suggestions.rs) | [cron/suggestions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/suggestions.py) | 1.0.6 | 一部対応 | 定期処理の提案の保存と参照。利用画面は未接続 |
| [cron/unreachable_retry](cron/unreachable_retry.rs) | [cron/unreachable_retry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/unreachable_retry.py) | 1.0.6 | 一部対応 | モデル到達不能時の段階的再試行。次回の定期実行時刻は呼び出し側で指定 |
| [cron/worker_bootstrap](cron/worker_bootstrap.rs) | [cron/worker_bootstrap.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cron/worker_bootstrap.py) | 1.0.6 | 一部対応 | 専用ワーカーの起動フラグを子プロセス単位で管理。依存初期化は明示指定 |
| [コマンド権限](gateway/slash_access.rs) | [gateway/slash_access.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/slash_access.py) | 1.0.6 | 一部対応 | DM・グループ別の管理者と許可コマンド、承認・拒否の判定。旧コマンド名の変換は未対応 |
| [Gateway承認待ち](approval/gateway_wait.rs) | [approval/gateway_wait.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/gateway_wait.py) | 1.0.6 | 一部対応 | 直列実行、要求ID必須、時間切れで拒否。一括承認・共有ルームは未対応 |
| [承認と記憶](approval/gate.rs) | [approval/gate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/gate.py) | 1.0.6 | 一部対応 | 人の承認、同一操作のセッション・永続記憶、取消。承認画面は呼び出し元が提供 |
| [書き込み前検査](plugins/security-guidance/__init__.rs) | [security-guidance/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/security-guidance/__init__.py) | 1.0.6 | 一部対応 | 警告・拒否をライブラリで提供。ツール連携は未対応 |
| [検出ルール](plugins/security-guidance/patterns.rs) | [security-guidance/patterns.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/security-guidance/patterns.py) | 1.0.6 | 一部対応（独自実装） | 両版で .env 系のNode.js証明書検証無効化とGitHub Actionsの一括書き込み権限を検出。拡張版はPEM秘密鍵ヘッダーとRustの証明書検証無効化も検出 |
| [ツール呼び出し](tools/calls.rs) | [`tools/calls.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/calls.py) | 1.0.6 | 一部対応 | `todo_list`（旧名 `todo`）のみ実行。未登録ツールにはエラーを返す |
| [タスク管理](tools/todo_tool.rs) | [`tools/todo_tool.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/todo_tool.py) | 1.0.6 | 一部対応 | 読み取り・置換・IDによる更新に対応。不正な項目の扱いはビルド別。保存済みタスクの版番号も復元 |
| [Gateway用キー](session_keys.rs) | [`session_keys.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_keys.py) | 1.0.6 | 一部対応 | 空の名前空間を `default` と解釈。メッセージの配送は未対応 |
| [保存用キー](persistence/core/keys.rs) | [`persistence/core/keys.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/keys.py) | 1.0.6 | 一部対応 | 名前空間の判定のみ。空の名前空間は無効とし、データベースには書き込まない |
| [呼び出しID](session_rules/turns.rs) | [`session_rules/turns.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/turns.py) | 1.0.6 | 一部対応 | `call_id` を `id` より優先。複合IDは先頭の識別子を利用。ターン全体の復旧は未対応 |
| [ツール引数の解釈](session_rules/tool_call_entries.rs) | [`session_rules/tool_call_entries.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/tool_call_entries.py) | 1.0.6 | 一部対応 | 旧名 `todo` の実行と履歴上の旧名照合に対応。`tool_call` の解析は厳密なJSONと文字列名に限定し、ブリッジ実行は未対応 |
| [呼び出しごとのUID](session_rules/tool_call_uids.rs) | [`session_rules/tool_call_uids.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/tool_call_uids.py) | 1.0.6 | 一部対応 | UIDの対応表を正規化し、未設定の位置のみ呼び出し側の生成関数で補完。履歴の読み込み時には生成しない |
| [履歴の照合](session_rules/recovery.rs) | [`session_rules/recovery.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/recovery.py) | 1.0.6 | 一部対応 | 主ID・別名・複合IDをツール名と実行ごとのUIDで照合。別の呼び出しのIDをつなげた結果は拒否 |
| [結果の整合性](session_rules/plain_batches.rs) | [`session_rules/plain_batches.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/plain_batches.py) | 1.0.6 | 一部対応 | 呼び出し・結果が順番通りに一対一で対応する区間を判定。別名の衝突や識別子の矛盾を検出 |
| [結果の順序修復](session_rules/tool_result_order.rs) | [`session_rules/tool_result_order.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/tool_result_order.py) | 1.0.6 | 一部対応 | 一部欠落でも対応先が一意なら、存在する結果だけを呼び出し順に並べる。対応が曖昧な区間は変更しない |
| [未完了判定](session_rules/tool_outcomes.rs) | [`session_rules/tool_outcomes.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/tool_outcomes.py) | 1.0.6 | 一部対応 | 中断、タイムアウト、処理結果不明、出力の保存失敗を判定 |
| [回答の再開判定](session_rules/safe_continuation.rs) | [`session_rules/safe_continuation.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/safe_continuation.py) | 1.0.6 | 一部対応 | 保存済みの直列呼び出しと結果を照合。並列・不明・回答開始済みは拒否 |
| [内部通知](session_rules/display_kinds.rs) | [`session_rules/display_kinds.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/display_kinds.py) | 1.0.6 | 一部対応 | 内部通知3種を手入力と区別 |
| [セッション復旧](agent/session_persistence.rs) | [`agent/session_persistence.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/session_persistence.py) | 1.0.6 | 一部対応 | 保存した履歴とタスクを復元。ツール呼び出し前の入力だけなら同じ入力で再試行可能 |
| [セッション保存](persistence/sqlite/conversation/sessions.rs) | [`persistence/sqlite/conversation/sessions.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/sessions.py) | 1.0.6 | 一部対応 | 専用SQLite形式でセッションごとに版を管理。上流DBの直接利用は対象外 |
| [セッション保持](session_retention.rs) | [`session_retention.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_retention.py) | 1.0.6 | 一部対応 | 単独の完了済みセッションを日数で選択。手動・自動を区別して復元。系譜単位の処理と削除は未対応 |
| [整理対象の選択](persistence/sqlite/housekeeping/maintenance.rs) | [`persistence/sqlite/housekeeping/maintenance.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/maintenance.py) | 1.0.6 | 一部対応 | 固定済み・未完了・更新日時不明を除外。ID順に取得 |
| [保守情報](persistence/sqlite/housekeeping/state_meta.rs) | [`persistence/sqlite/housekeeping/state_meta.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/state_meta.py) | 1.0.6 | 一部対応 | 自動整理の最終実行日時をDBごとに記録 |
| [メッセージ保存](persistence/sqlite/conversation/messages.rs) | [`persistence/sqlite/conversation/messages.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/messages.py) | 1.0.6 | 一部対応 | 履歴の順序を保存し、上限超過と欠落を検出。ツール結果とタスクを同一トランザクションで更新 |
| [設定ホーム](hermes_constants.rs) | [`hermes_constants.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_constants.py) | 1.0.6 | 一部対応 | 両版とも `AMATERAS_HOME`、既定は `~/.amateras`。旧設定は参照しない |

履歴の整合性判定と並べ直しはRustライブラリから利用できます。`order_tool_results_by_call(&mut messages)` は履歴をその場で更新し、修復したグループ数を返します。モデルに渡す履歴は必要な場合だけ並べ直します。SQLiteの記録順は変えず、再開可否は保存時の履歴で判定します。欠落した結果の補完やツールの再実行は行いません。[テスト例](tests/session_rules.rs)で対象範囲を確認できます。

### 定期ジョブの保存（Rust API）

`cron::CronStore::open(home)` は指定したプロファイルの `cron/jobs.json` を読み書きします。作成時に `paused` を指定すると、実行予定を確定せずに保存できます。ジョブ名が重複した場合はIDで指定します。

```rust
use amateras_agent::cron::CronStore;
use serde_json::json;

fn save_report(home: &std::path::Path) -> Result<String, String> {
    let store = CronStore::open(home)?;
    let job = store.create_job(&json!({
        "name": "週次レポート",
        "schedule": "0 9 * * MON",
        "timezone": "Asia/Tokyo",
        "prompt": "今週の作業を要約する",
        "paused": true,
        "deliver": "local"
    }))?;
    Ok(job["id"].as_str().ok_or("missing job ID")?.to_owned())
}
```

保存処理はプロファイル内のSQLiteロックを使用します。同じJSONファイルを外部ツールから同時に編集しないでください。常駐スケジューラーの起動や外部サービスへの接続は行いません。

### 期限を迎えたジョブの単回実行（Rust API）

`LocalRuntime::run_due` は、指定したIDだけを調べ、実行時刻を迎えたジョブを順に処理します。保存時に一時停止したジョブは `CronStore::resume_job` で再開します。対象IDが空の場合、推論は行いません。

```rust
use amateras_agent::{Provider, cron::{CronStore, LocalRuntime}};
use serde_json::Value;

fn run_report(
    store: CronStore,
    profile: &str,
    job_id: &str,
    provider: impl Provider,
) -> Result<usize, String> {
    let runtime = LocalRuntime::new(store, profile, Value::Null, provider);
    runtime.run_due(&[job_id])
}
```

この経路は、渡されたプロバイダーの `answer_only` を使います。送信先と認証はプロバイダーの設定に従います。モデル固定、外部配信、スクリプト、監視、スキル、ツール、別セッションの参照を必要とするジョブは拒否します。返り値は処理件数で、成否は `CronStore::get_job` の `last_status` を確認してください。繰り返しの起動は呼び出し側で行います。

### 未対応・保留・対象外

以下も同じ参照版を基準にしています。

| 機能 | 対応状況 | 方針 |
|---|---|---|
| 推論プロバイダーへの直接接続 | 未対応 | 利用者が明示した接続先を扱う予定 |
| 上流DBからの移行 | 未対応 | 既存の上流DBを自動変換しない |
| 定期実行 | 一部対応 | Rust APIで実行履歴、引き継ぎ、取消要求と配信待ちを管理。常駐運転と外部送信は未対応 |
| Bot、音声、ブラウザ、シェル、端末UI | 未対応 | 機能ごとに段階的に移植 |
| スキル、その他のプラグイン、デスクトップアプリ | 保留 | 個別のライセンス、依存先、必要な権限を確認 |
| Nousの認証・課金・契約・Portal連携 | 対象外 | 認証情報やOAuthクライアントIDを引き継がず、Nousのサービスには接続しない |
| 上流の自動更新、テレメトリ、プラグインカタログ | 対象外 | 自動送信や上流からの自動インストールを行わない |

## Amateras Agent独自の変更点

- **標準入出力でモデルを差し替え** — [標準入出力アダプター](native/stdio.rs)は、会話履歴 `messages` とツール定義 `tools` をJSON Linesで出力します。呼び出し側は、各要求に対してアシスタントメッセージまたはChat Completions形式の応答を1行ずつ返します。ツール引数はJSON文字列で渡します。
- **実行量の制限** — CLIでは1ターンあたり最大12回のモデル要求、1応答あたり最大32件のツール呼び出し、入力1行あたり最大1 MiBに制限します。標準入力が途中で閉じた場合はエラーで終了します。

## ライセンス

Amateras Agentは[MITライセンス](LICENSE)で提供します。[移植元の著作権・許諾表示](notices/Hermes-Agent.txt)と[依存パッケージの表示](notices/)を同梱しています。SQLite本体はシステムライブラリを使用します。
