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

SQLite接続時に保存済みの機能マーカーと書き込み元情報を確認します。未対応の機能が使用中の場合や、書き込み元の記録を解析できない場合は `incompatible_saved_state` を返して処理を止めます。書き込み元の記録自体がない従来のデータベースも、対応するスキーマと機能の範囲で開けます。マーカーを手動で削除せず、対応するバージョンで開いてください。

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
| [会話ループ](agent/conversation_loop.rs) | [`agent/conversation_loop.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_loop.py) | 1.0.6 | 一部対応 | ツールを順番に実行し、結果を次の要求に含める。明示的な圧縮と上限超過時の再試行に対応。並列ツール実行は未対応 |
| [コマンドライン](cli.rs) | [`cli.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/cli.py) | 1.0.6 | 一部対応 | 両版で会話・復旧・固定・手動整理、拡張版で `profile`、`step`、`check-write`、環境変数による自動整理を提供。対話シェルやセットアップ機能は未対応 |
| [操作別ポリシー](approval/tool_policy.rs) | [approval/tool_policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/tool_policy.py) | 1.0.6 | 一部対応 | 最終引数による判定。複雑なglobや宛先文字列の分解は未対応 |
| [承認者の判定](gateway/approval_actor.rs) | [gateway/approval_actor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/approval_actor.py) | 1.0.6 | 一部対応 | 依頼者・指定承認者・管理者の照合。会話の範囲を確認。ボタンやリアクションの受信は未対応 |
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
| [activity](session_rules/activity.rs) | [session_rules/activity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/activity.py) | 1.0.6 | 一部対応 | 活動時刻、直近のメッセージと由来の要約 |
| [api_payloads](session_rules/api_payloads.rs) | [session_rules/api_payloads.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/api_payloads.py) | 1.0.6 | 一部対応 | 音声を含む履歴の投影、画像データの照合と縮小 |
| [automation](session_rules/automation.rs) | [session_rules/automation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/automation.py) | 1.0.6 | 一部対応 | 目標・ループ・ハートビートの状態と完了情報。ジョブ実行は未対応 |
| [checkpoints](session_rules/checkpoints.rs) | [session_rules/checkpoints.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/checkpoints.py) | 1.0.6 | 対応 | 有効な圧縮チェックポイントの判別、除去、最新の保持行 |
| [hosted_attachments](session_rules/hosted_attachments.rs) | [session_rules/hosted_attachments.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/hosted_attachments.py) | 1.0.6 | 一部対応 | 添付一覧と容量・重複検査。検索文字列のUnicode正規化は限定的 |
| [hosted_rooms](session_rules/hosted_rooms.rs) | [session_rules/hosted_rooms.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/hosted_rooms.py) | 1.0.6 | 一部対応 | ルーム構成、参加者変更、複製、権限移譲と作業記録の検査。型変換とエラー分類に差異 |
| [hosted_tasks](session_rules/hosted_tasks.rs) | [session_rules/hosted_tasks.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/hosted_tasks.py) | 1.0.6 | 一部対応 | タスク正規化、出典・添付の照合、既読位置。整数はi64の範囲 |
| [imports](session_rules/imports.rs) | [session_rules/imports.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/imports.py) | 1.0.6 | 一部対応 | インポート前の全行検査と正規化。型変換とエラー位置に差異 |
| [legacy_local](session_rules/legacy_local.rs) | [session_rules/legacy_local.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/legacy_local.py) | 1.0.6 | 一部対応 | 旧履歴の所有者・ログイン・移行前の関連付けを照合。永続層との連携は未対応 |
| [onboarding_first_tasks](session_rules/onboarding_first_tasks.rs) | [session_rules/onboarding_first_tasks.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/onboarding_first_tasks.py) | 1.0.6 | 一部対応 | 初期タスク候補と自由入力。Amateras用に名称を変更し外部サービスへの誘導を除外 |
| [onboarding_flow](session_rules/onboarding_flow.rs) | [session_rules/onboarding_flow.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/onboarding_flow.py) | 1.0.6 | 一部対応 | 初期設定の遷移、再開と入力検証。画面・保存処理は未接続 |
| [local_create](session_rules/local_create.rs) | [session_rules/local_create.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/local_create.py) | 1.0.6 | 一部対応 | 作成要求の再送比較と環境変数の絞り込み。ローカル作成APIは未接続 |
| [media](session_rules/media.rs) | [session_rules/media.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/media.py) | 1.0.6 | 一部対応 | 添付と退避済みファイルの参照抽出。ファイルの削除は行わない |
| [prompt_commands](session_rules/prompt_commands.rs) | [session_rules/prompt_commands.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/prompt_commands.py) | 1.0.6 | 一部対応 | コマンド表示の復元。対応コマンドは限定 |
| [replay_blocks](session_rules/replay_blocks.rs) | [session_rules/replay_blocks.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/replay_blocks.py) | 1.0.6 | 一部対応 | 再生ブロックの順序と編集 |
| [results](session_rules/results.rs) | [session_rules/results.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/results.py) | 1.0.6 | 一部対応 | 現ターンの結果抽出。複雑な圧縮要約からの再構成は未対応 |
| [route_entries](session_rules/route_entries.rs) | [session_rules/route_entries.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/route_entries.py) | 1.0.6 | 一部対応 | 経路キーと固定プロンプトの検証。日時の完全な相互変換は未対応 |
| [session_ids](session_rules/session_ids.rs) | [session_rules/session_ids.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/session_ids.py) | 1.0.6 | 一部対応 | 日時とランダム値を使ったID発行、既存形式の識別。数字判定はASCII |
| [state_compat](session_rules/state_compat.rs) | [session_rules/state_compat.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/state_compat.py) | 1.0.6 | 一部対応 | 書き込み元と使用中機能の照合。SQLite接続時に未対応の状態を拒否 |
| [surfaces](session_rules/surfaces.rs) | [session_rules/surfaces.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/surfaces.py) | 1.0.6 | 対応 | 作成元ラベルの変換と保存用ラベルの区別 |
| [timestamps](session_rules/timestamps.rs) | [session_rules/timestamps.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/timestamps.py) | 1.0.6 | 一部対応 | 先頭に連続する時刻表記の除去。数字判定はASCII |
| [turn_spans](session_rules/turn_spans.rs) | [session_rules/turn_spans.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/turn_spans.py) | 1.0.6 | 一部対応 | 結合メッセージの範囲検証、本文の差し替え |
| [user_provenance](session_rules/user_provenance.rs) | [session_rules/user_provenance.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/user_provenance.py) | 1.0.6 | 一部対応 | 利用者発言と内部通知の区別。実行時の文面判定はホストが提供 |
| [voice_transcripts](session_rules/voice_transcripts.rs) | [session_rules/voice_transcripts.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/voice_transcripts.py) | 1.0.6 | 一部対応 | 音声履歴の重複除去、表示用と引継ぎ用の分離、引用量制限 |
| [履歴の照合](session_rules/recovery.rs) | [`session_rules/recovery.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/recovery.py) | 1.0.6 | 一部対応 | 主ID・別名・複合IDをツール名と実行ごとのUIDで照合。別の呼び出しのIDをつなげた結果は拒否 |
| [結果の整合性](session_rules/plain_batches.rs) | [`session_rules/plain_batches.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/plain_batches.py) | 1.0.6 | 一部対応 | 呼び出し・結果が順番通りに一対一で対応する区間を判定。別名の衝突や識別子の矛盾を検出 |
| [結果の順序修復](session_rules/tool_result_order.rs) | [`session_rules/tool_result_order.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/tool_result_order.py) | 1.0.6 | 一部対応 | 一部欠落でも対応先が一意なら、存在する結果だけを呼び出し順に並べる。対応が曖昧な区間は変更しない |
| [未完了判定](session_rules/tool_outcomes.rs) | [`session_rules/tool_outcomes.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/tool_outcomes.py) | 1.0.6 | 一部対応 | 中断、タイムアウト、処理結果不明、出力の保存失敗を判定 |
| [回答の再開判定](session_rules/safe_continuation.rs) | [`session_rules/safe_continuation.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/safe_continuation.py) | 1.0.6 | 一部対応 | 保存済みの直列呼び出しと結果を照合。並列・不明・回答開始済みは拒否 |
| [内部通知](session_rules/display_kinds.rs) | [`session_rules/display_kinds.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_rules/display_kinds.py) | 1.0.6 | 対応 | 内部通知と利用者入力の表示判定、生成元と表示メタデータの処理 |
| [セッション復旧](agent/session_persistence.rs) | [`agent/session_persistence.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/session_persistence.py) | 1.0.6 | 一部対応 | 保存した履歴とタスクを復元。ツール呼び出し前の入力だけなら同じ入力で再試行可能 |
| [セッション保存](persistence/sqlite/conversation/sessions.rs) | [`persistence/sqlite/conversation/sessions.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/sessions.py) | 1.0.6 | 一部対応 | 専用SQLite形式でセッションごとに版を管理。上流DBの直接利用は対象外 |
| [セッション保持](session_retention.rs) | [`session_retention.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_retention.py) | 1.0.6 | 一部対応 | 単独の完了済みセッションを日数で選択。手動・自動を区別して復元。系譜単位の処理と削除は未対応 |
| [整理対象の選択](persistence/sqlite/housekeeping/maintenance.rs) | [`persistence/sqlite/housekeeping/maintenance.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/maintenance.py) | 1.0.6 | 一部対応 | 固定済み・未完了・更新日時不明を除外。ID順に取得 |
| [保守情報](persistence/sqlite/housekeeping/state_meta.rs) | [`persistence/sqlite/housekeeping/state_meta.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/state_meta.py) | 1.0.6 | 一部対応 | 自動整理の最終実行日時をDBごとに記録 |
| [メッセージ保存](persistence/sqlite/conversation/messages.rs) | [`persistence/sqlite/conversation/messages.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/messages.py) | 1.0.6 | 一部対応 | 履歴の順序を保存し、上限超過と欠落を検出。ツール結果とタスクを同一トランザクションで更新 |
| [設定ホーム](hermes_constants.rs) | [`hermes_constants.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_constants.py) | 1.0.6 | 一部対応 | 両版とも `AMATERAS_HOME`、既定は `~/.amateras`。旧設定は参照しない |
| [agent/compaction/_in_place](agent/compaction/_in_place.rs) | [agent/compaction/_in_place.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/_in_place.py) | 1.0.6 | 対応 | 旧設定の警告と同一セッション内での圧縮 |
| [agent/compaction/_scaffolding](agent/compaction/_scaffolding.rs) | [agent/compaction/_scaffolding.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/_scaffolding.py) | 1.0.6 | 一部対応 | 合成メッセージ判定とタスク一覧の除去。日時と要約の識別は一部対応 |
| [agent/compaction/anchors](agent/compaction/anchors.rs) | [agent/compaction/anchors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/anchors.py) | 1.0.6 | 一部対応 | 履歴からの手掛かり抽出。識別子の検出範囲に制限あり |
| [agent/compaction/assembly](agent/compaction/assembly.rs) | [agent/compaction/assembly.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/assembly.py) | 1.0.6 | 一部対応 | 再保存用の行複製とテンプレートに見える役割の判定 |
| [agent/compaction/compression_lock_attestation](agent/compaction/compression_lock_attestation.rs) | [agent/compaction/compression_lock_attestation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/compression_lock_attestation.py) | 1.0.6 | 対応 | 圧縮ロックの保有確認 |
| [agent/compaction/conversation_compression_archive](agent/compaction/conversation_compression_archive.rs) | [agent/compaction/conversation_compression_archive.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_archive.py) | 1.0.6 | 一部対応 | 履歴の重複除外と保存範囲の計算。書込み先は呼出側が提供 |
| [agent/compaction/conversation_compression_checkpoint](agent/compaction/conversation_compression_checkpoint.rs) | [agent/compaction/conversation_compression_checkpoint.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_checkpoint.py) | 1.0.6 | 対応 | 圧縮前のチェックポイント要否と抑止記録 |
| [agent/compaction/conversation_compression_deadline](agent/compaction/conversation_compression_deadline.rs) | [agent/compaction/conversation_compression_deadline.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_deadline.py) | 1.0.6 | 一部対応 | 期限の管理。スレッド間の引き継ぎは明示指定 |
| [agent/compaction/conversation_compression_fence](agent/compaction/conversation_compression_fence.rs) | [agent/compaction/conversation_compression_fence.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_fence.py) | 1.0.6 | 対応 | 確定処理と取消の排他制御 |
| [agent/compaction/conversation_compression_lease](agent/compaction/conversation_compression_lease.rs) | [agent/compaction/conversation_compression_lease.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_lease.py) | 1.0.6 | 一部対応 | ロックの取得と延長。実DBとの接続は未対応 |
| [agent/compaction/conversation_compression_manual](agent/compaction/conversation_compression_manual.rs) | [agent/compaction/conversation_compression_manual.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_manual.py) | 1.0.6 | 一部対応 | プレビュー、範囲指定と圧縮結果の判定。要約処理は呼出側が提供 |
| [agent/compaction/conversation_compression_scaffolding](agent/compaction/conversation_compression_scaffolding.rs) | [agent/compaction/conversation_compression_scaffolding.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_scaffolding.py) | 1.0.6 | 一部対応 | 合成メッセージ処理の互換モジュール |
| [agent/compaction/conversation_compression_store](agent/compaction/conversation_compression_store.rs) | [agent/compaction/conversation_compression_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_store.py) | 1.0.6 | 一部対応 | 履歴の補完と待機状態の復元。保存先は呼出側が提供 |
| [agent/compaction/conversation_compression_watermark](agent/compaction/conversation_compression_watermark.rs) | [agent/compaction/conversation_compression_watermark.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_watermark.py) | 1.0.6 | 対応 | 保存した履歴と保持中の履歴の新旧判定 |
| [agent/compaction/cut_plan](agent/compaction/cut_plan.rs) | [agent/compaction/cut_plan.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/cut_plan.py) | 1.0.6 | 対応 | 履歴の分割とツール呼出・結果の対応維持 |
| [agent/compaction/guard](agent/compaction/guard.rs) | [agent/compaction/guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/guard.py) | 1.0.6 | 対応 | 再試行の抑制と再開条件の判定 |
| [agent/compaction/policy](agent/compaction/policy.rs) | [agent/compaction/policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/policy.py) | 1.0.6 | 一部対応 | 設定とモデル制限からの圧縮予算の計算 |
| [agent/compaction/row_kinds](agent/compaction/row_kinds.rs) | [agent/compaction/row_kinds.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/row_kinds.py) | 1.0.6 | 一部対応 | 履歴行の分類。要約・合成行の一部判定に制限あり |
| [agent/message_metadata](agent/message_metadata.rs) | [agent/message_metadata.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/message_metadata.py) | 1.0.6 | 一部対応 | データ利用要件の統合、送信前除去と復元 |
| [hermes_cli/partial_compress](hermes_cli/partial_compress.rs) | [hermes_cli/partial_compress.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_cli/partial_compress.py) | 1.0.6 | 対応 | 手動圧縮の引数、履歴分割、再結合とプレビュー |
| [agent/compaction/_engine_bindings](agent/compaction/_engine_bindings.rs) | [agent/compaction/_engine_bindings.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/_engine_bindings.py) | 1.0.6 | 一部対応 | プロファイル別DBの遅延取得と通知の確定。実DB接続は呼出側から提供 |
| [agent/context_engine/contract](agent/context_engine/contract.rs) | [agent/context_engine/contract.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_engine/contract.py) | 1.0.6 | 一部対応 | 圧縮の開始・終了イベントとターン履歴の受渡し。標準エンジンの実装は未対応 |
| [agent/context_engine/host](agent/context_engine/host.rs) | [agent/context_engine/host.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_engine/host.py) | 1.0.6 | 一部対応 | 実行主体の識別、圧縮の完了管理と通知保留。標準エンジンの初期化は未対応 |
| [agent/compaction/conversation_compression_codex](agent/compaction/conversation_compression_codex.rs) | [agent/compaction/conversation_compression_codex.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_codex.py) | 1.0.6 | 一部対応 | Codex管理スレッドの圧縮制御と失敗時の待機。通信は呼出側が提供 |
| [agent/compaction/conversation_compression_recovery](agent/compaction/conversation_compression_recovery.rs) | [agent/compaction/conversation_compression_recovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_recovery.py) | 1.0.6 | 一部対応 | 旧セッションの子履歴への復旧と孤立した親の再開。SQLiteからの復旧に対応。通常の会話ループは未接続 |
| [agent/compaction/session](agent/compaction/session.rs) | [agent/compaction/session.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/session.py) | 1.0.6 | 一部対応 | 自動・手動圧縮の受付と結果管理。モデル別の厳密な使用量は呼出側が提供 |
| [agent/compaction/skills](agent/compaction/skills.rs) | [agent/compaction/skills.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/skills.py) | 1.0.6 | 一部対応 | スキル参照の保持と再読込案内。自動読込の一部の境界判定は未対応 |
| [agent/compaction/summary](agent/compaction/summary.rs) | [agent/compaction/summary.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/summary.py) | 1.0.6 | 一部対応 | 要約失敗の待機時間、拒否応答と保存済みマーカー。指定されたバックエンドによる要約とローカル代替に対応。プロバイダー別判定は一部未対応 |
| [agent/context_compressor](agent/context_compressor.rs) | [agent/context_compressor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_compressor.py) | 1.0.6 | 一部対応 | 要約、再試行の抑止、待機期限の保存・復元。要約先と情報利用条件は呼出側が指定 |
| [agent/session_activity](agent/session_activity.rs) | [agent/session_activity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/session_activity.py) | 1.0.6 | 一部対応 | 発話中と保守時の活動記録、スリープ補正。多言語表示は未対応 |
| [agent/compaction/_feasibility](agent/compaction/_feasibility.rs) | [agent/compaction/_feasibility.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/_feasibility.py) | 1.0.6 | 一部対応 | 経路変更時の再評価、閾値と保持予算。モデル情報は呼出側が提供 |
| [agent/compaction/context_accounting](agent/compaction/context_accounting.rs) | [agent/compaction/context_accounting.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/context_accounting.py) | 1.0.6 | 一部対応 | 使用量の差分計算、画像コストの補正と再開時の照合。モデル情報は呼出側が提供 |
| [agent/compaction/context_pin](agent/compaction/context_pin.rs) | [agent/compaction/context_pin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/context_pin.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/conversation_compression_feasibility](agent/compaction/conversation_compression_feasibility.rs) | [agent/compaction/conversation_compression_feasibility.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_feasibility.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/image_token_cost](agent/compaction/image_token_cost.rs) | [agent/compaction/image_token_cost.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/image_token_cost.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/usage_anchor](agent/compaction/usage_anchor.rs) | [agent/compaction/usage_anchor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/usage_anchor.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compression_lock_attestation](agent/compression_lock_attestation.rs) | [agent/compression_lock_attestation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compression_lock_attestation.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/context_compressor_handoff_drive](agent/context_compressor_handoff_drive.rs) | [agent/context_compressor_handoff_drive.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_compressor_handoff_drive.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/context_compressor_summary](agent/context_compressor_summary.rs) | [agent/context_compressor_summary.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_compressor_summary.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/context_pin](agent/context_pin.rs) | [agent/context_pin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_pin.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression_archive](agent/conversation_compression_archive.rs) | [agent/conversation_compression_archive.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_archive.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression_checkpoint](agent/conversation_compression_checkpoint.rs) | [agent/conversation_compression_checkpoint.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_checkpoint.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression_feasibility](agent/conversation_compression_feasibility.rs) | [agent/conversation_compression_feasibility.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_feasibility.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression_manual](agent/conversation_compression_manual.rs) | [agent/conversation_compression_manual.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_manual.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression_scaffolding](agent/conversation_compression_scaffolding.rs) | [agent/conversation_compression_scaffolding.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_scaffolding.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression_store](agent/conversation_compression_store.rs) | [agent/conversation_compression_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_store.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression_watermark](agent/conversation_compression_watermark.rs) | [agent/conversation_compression_watermark.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_watermark.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/image_token_cost](agent/image_token_cost.rs) | [agent/image_token_cost.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/image_token_cost.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/usage_anchor](agent/usage_anchor.rs) | [agent/usage_anchor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/usage_anchor.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [persistence/sqlite/_schema_ddl](persistence/sqlite/_schema_ddl.rs) | [persistence/sqlite/_schema_ddl.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_schema_ddl.py) | 1.0.6 | 一部対応 | 圧縮用の列とロックテーブル。全体のスキーマ移行は未対応 |
| [persistence/sqlite/conversation/_store/compression](persistence/sqlite/conversation/_store/compression.rs) | [persistence/sqlite/conversation/_store/compression.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/compression.py) | 1.0.6 | 一部対応 | SQLiteでの待機期限の保存、取消時の復元と連続失敗の管理。旧履歴の復旧に対応。子セッション発行に対応。表示用の属性は一部未対応 |
| [agent/compaction/session_host](agent/compaction/session_host.rs) | [agent/compaction/session_host.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/session_host.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/turn/runtime_bridge](agent/compaction/turn/runtime_bridge.rs) | [agent/compaction/turn/runtime_bridge.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/turn/runtime_bridge.py) | 1.0.6 | 一部対応 | 圧縮時の保存、ロック、所有者確認。実行環境は呼出側が提供 |
| [agent/compression_automation](agent/compression_automation.rs) | [agent/compression_automation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compression_automation.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [persistence/sqlite/authority/coordination](persistence/sqlite/authority/coordination.rs) | [persistence/sqlite/authority/coordination.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/coordination.py) | 1.0.6 | 一部対応 | 圧縮ロックとターンの排他制御。配信調停は未対応 |
| [agent/compaction/attempt](agent/compaction/attempt.rs) | [agent/compaction/attempt.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/attempt.py) | 1.0.6 | 一部対応 | モデル別の閾値と履歴分割。ツール応答の保全と先頭履歴の保護 |
| [agent/compaction/conversation_compression_reply_anchor](agent/compaction/conversation_compression_reply_anchor.rs) | [agent/compaction/conversation_compression_reply_anchor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_reply_anchor.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/summary_input](agent/compaction/summary_input.rs) | [agent/compaction/summary_input.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/summary_input.py) | 1.0.6 | 一部対応 | 要約入力の組み立てと長さ制御。プロバイダー固有処理は一部未対応 |
| [agent/compaction/transcript_anchors](agent/compaction/transcript_anchors.rs) | [agent/compaction/transcript_anchors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/transcript_anchors.py) | 1.0.6 | 一部対応 | 進行中の依頼と直前の回答の保全。複合ターンの判定は一部未対応 |
| [agent/context_compressor_tail](agent/context_compressor_tail.rs) | [agent/context_compressor_tail.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_compressor_tail.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/context_compressor_window](agent/context_compressor_window.rs) | [agent/context_compressor_window.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_compressor_window.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/conversation_compression](agent/conversation_compression.rs) | [agent/conversation_compression.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression.py) | 1.0.6 | 一部対応 | 会話中の圧縮判定、上限超過時の再試行と履歴確定。既定では要約モデルを呼び出さない |
| [agent/conversation_compression_reply_anchor](agent/conversation_compression_reply_anchor.rs) | [agent/conversation_compression_reply_anchor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_reply_anchor.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [persistence/sqlite/conversation/_store/messages](persistence/sqlite/conversation/_store/messages.rs) | [persistence/sqlite/conversation/_store/messages.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/messages.py) | 1.0.6 | 一部対応 | 圧縮前の履歴退避と世代照合、同一セッションへの保存。巻き戻し表示は未対応 |
| [agent/compaction/prepared_compaction](agent/compaction/prepared_compaction.rs) | [agent/compaction/prepared_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/prepared_compaction.py) | 1.0.6 | 一部対応 | 事前要約の照合と再利用。実行環境の設定は呼出側から提供 |
| [agent/prepared_compaction](agent/prepared_compaction.rs) | [agent/prepared_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prepared_compaction.py) | 1.0.6 | 一部対応 | 事前要約の照合と再利用。実行環境の設定は呼出側から提供 |
| [agent/agent_init_compression_notice](agent/agent_init_compression_notice.rs) | [agent/agent_init_compression_notice.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init_compression_notice.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/agent_init_compression_notice](agent/compaction/agent_init_compression_notice.rs) | [agent/compaction/agent_init_compression_notice.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/agent_init_compression_notice.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/compaction_display](agent/compaction/compaction_display.rs) | [agent/compaction/compaction_display.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/compaction_display.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/compaction_events](agent/compaction/compaction_events.rs) | [agent/compaction/compaction_events.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/compaction_events.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/compression_automation](agent/compaction/compression_automation.rs) | [agent/compaction/compression_automation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/compression_automation.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/context_breakdown](agent/compaction/context_breakdown.rs) | [agent/compaction/context_breakdown.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/context_breakdown.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/context_compressor_handoff_drive](agent/compaction/context_compressor_handoff_drive.rs) | [agent/compaction/context_compressor_handoff_drive.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/context_compressor_handoff_drive.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/conversation_compression_image_shrink](agent/compaction/conversation_compression_image_shrink.rs) | [agent/compaction/conversation_compression_image_shrink.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_image_shrink.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/conversation_compression_timeout](agent/compaction/conversation_compression_timeout.rs) | [agent/compaction/conversation_compression_timeout.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/conversation_compression_timeout.py) | 1.0.6 | 一部対応 | 圧縮の待機上限、進捗監視、中断とコミットの調停 |
| [agent/compaction/manual_compression_feedback](agent/compaction/manual_compression_feedback.rs) | [agent/compaction/manual_compression_feedback.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/manual_compression_feedback.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/media](agent/compaction/media.rs) | [agent/compaction/media.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/media.py) | 1.0.6 | 一部対応 | 画像を含む履歴の圧縮。画像処理は呼出側で提供 |
| [agent/compaction/native_compaction](agent/compaction/native_compaction.rs) | [agent/compaction/native_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/native_compaction.py) | 1.0.6 | 一部対応 | モデル固有の圧縮要求と応答処理。自動接続なし |
| [agent/compaction/relay_compaction](agent/compaction/relay_compaction.rs) | [agent/compaction/relay_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/relay_compaction.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/replay_cleanup](agent/compaction/replay_cleanup.rs) | [agent/compaction/replay_cleanup.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/replay_cleanup.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/stubs](agent/compaction/stubs.rs) | [agent/compaction/stubs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/stubs.py) | 1.0.6 | 一部対応 | 履歴の整理と圧縮マーカー |
| [agent/compaction/turn/preflight_flow](agent/compaction/turn/preflight_flow.rs) | [agent/compaction/turn/preflight_flow.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/turn/preflight_flow.py) | 1.0.6 | 一部対応 | 送信前の圧縮判定と上限管理。モデル実行は呼出側で指定 |
| [agent/compaction/turn_context_compaction](agent/compaction/turn_context_compaction.rs) | [agent/compaction/turn_context_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/turn_context_compaction.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/turn_preflight](agent/compaction/turn_preflight.rs) | [agent/compaction/turn_preflight.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/turn_preflight.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction/ui/display](agent/compaction/ui/display.rs) | [agent/compaction/ui/display.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction/ui/display.py) | 1.0.6 | 一部対応 | 圧縮イベントとコンテキスト利用量の表示。外部への自動送信なし |
| [agent/compaction_display](agent/compaction_display.rs) | [agent/compaction_display.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction_display.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compaction_events](agent/compaction_events.rs) | [agent/compaction_events.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compaction_events.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/compression_marker](agent/compression_marker.rs) | [agent/compression_marker.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/compression_marker.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/context_breakdown](agent/context_breakdown.rs) | [agent/context_breakdown.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_breakdown.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/context_compressor_prune](agent/context_compressor_prune.rs) | [agent/context_compressor_prune.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_compressor_prune.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/context_default_record](agent/context_default_record.rs) | [agent/context_default_record.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_default_record.py) | 1.0.6 | 一部対応 | モデルごとの既定値・未確認・確認済みの区別。記録のスコープを呼出側で指定 |
| [agent/conversation_compression_image_shrink](agent/conversation_compression_image_shrink.rs) | [agent/conversation_compression_image_shrink.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_compression_image_shrink.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/manual_compression_feedback](agent/manual_compression_feedback.rs) | [agent/manual_compression_feedback.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/manual_compression_feedback.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/native_compaction](agent/native_compaction.rs) | [agent/native_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/native_compaction.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/output_budget_timeout](agent/output_budget_timeout.rs) | [agent/output_budget_timeout.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/output_budget_timeout.py) | 1.0.6 | 対応 | 出力トークン上限から待機時間の倍率を算出 |
| [agent/relay_compaction](agent/relay_compaction.rs) | [agent/relay_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/relay_compaction.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/replay_cleanup](agent/replay_cleanup.rs) | [agent/replay_cleanup.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/replay_cleanup.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/turn_context_compaction](agent/turn_context_compaction.rs) | [agent/turn_context_compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_context_compaction.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/turn_preflight](agent/turn_preflight.rs) | [agent/turn_preflight.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_preflight.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/turn_preflight_gate](agent/turn_preflight_gate.rs) | [agent/turn_preflight_gate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_preflight_gate.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |
| [agent/turn_proactive_prune](agent/turn_proactive_prune.rs) | [agent/turn_proactive_prune.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_proactive_prune.py) | 1.0.6 | 一部対応 | 旧モジュール名からの転送。対応範囲は転送先に準拠 |

履歴の整合性判定と並べ直しはRustライブラリから利用できます。`order_tool_results_by_call(&mut messages)` は履歴をその場で更新し、修復したグループ数を返します。モデルに渡す履歴は必要な場合だけ並べ直します。SQLiteの記録順は変えず、再開可否は保存時の履歴で判定します。欠落した結果の補完やツールの再実行は行いません。[テスト例](tests/session_rules.rs)で対象範囲を確認できます。

### 会話履歴の圧縮

Rust API の `Agent::turn_with_compaction` と `Session::turn_with_compaction` で、モデルへの送信前に履歴の長さを確認できます。呼出側が `CompactionSession` と要約エンジンを `Compression` に渡して有効にします。通常の `turn` は追加の推論を行いません。

`SummaryEngine` を使う場合は、要約を行う `SummaryBackend` と機密情報の除去処理を用意します。データ利用条件が付いた履歴は、必要な条件がすべて `allowed_data_use` に指定された場合だけ要約できます。別モデルで再試行するには `fallback_model` の明示設定が必要です。

SQLiteを使う `Session` では、完了したターンを `compress_context` で手動圧縮できます。圧縮前の履歴は同じDB内に保存されます。圧縮で古い履歴が削除されることはありません。

### 未対応・保留・対象外

以下も同じ参照版を基準にしています。

| 機能 | 対応状況 | 方針 |
|---|---|---|
| 推論プロバイダーへの直接接続 | 未対応 | 利用者が明示した接続先を扱う予定 |
| 上流DBからの移行 | 未対応 | 既存の上流DBを自動変換しない |
| Bot、定期実行、音声、ブラウザ、シェル、端末UI | 未対応 | 機能ごとに段階的に移植 |
| スキル、その他のプラグイン、デスクトップアプリ | 保留 | 個別のライセンス、依存先、必要な権限を確認 |
| Nousの認証・課金・契約・Portal連携 | 対象外 | 認証情報やOAuthクライアントIDを引き継がず、Nousのサービスには接続しない |
| 上流の自動更新、テレメトリ、プラグインカタログ | 対象外 | 自動送信や上流からの自動インストールを行わない |

## Amateras Agent独自の変更点

- **標準入出力でモデルを差し替え** — [標準入出力アダプター](native/stdio.rs)は、会話履歴 `messages` とツール定義 `tools` をJSON Linesで出力します。呼び出し側は、各要求に対してアシスタントメッセージまたはChat Completions形式の応答を1行ずつ返します。ツール引数はJSON文字列で渡します。
- **実行量の制限** — CLIでは1ターンあたり最大12回のモデル要求、1応答あたり最大32件のツール呼び出し、入力1行あたり最大1 MiBに制限します。標準入力が途中で閉じた場合はエラーで終了します。

## ライセンス

Amateras Agentは[MITライセンス](LICENSE)で提供します。[移植元の著作権・許諾表示](notices/Hermes-Agent.txt)と[依存パッケージの表示](notices/)を同梱しています。SQLite本体はシステムライブラリを使用します。
