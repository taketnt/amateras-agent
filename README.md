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

`claude auth status` で `loggedIn=true` と `authMethod=claude.ai` を確認します。契約種別や残量を保証するものではありません。`--provider claude-subscription-directsdk-experimental --session ID` を指定すると、指定したセッション内の過去のテキストと、ユーザーがメッセージに埋め込んだ対応画像も公式CLIに送ります。過去のユーザー発話ごとに、生成ターン数が0であることを示す応答を待ちます。確認できなければ以降の履歴と今回の質問を送りません。DirectSDKの入力ブロックではBase64のPNG、JPEG、GIF、WebPを扱います。外部画像URLは取得しません。ツールを含む履歴、データ利用条件が指定されたメッセージには対応していません。Amaterasは公式CLIと標準入出力で連携し、HTTP通信や認証ヘッダーを中継しません。CLI内部の追加生成や再送により、1回の呼び出しで複数回の通信が発生する場合があります。共有サーバーでの代理利用、認証情報の受け渡し、別プロバイダーへの自動切替は扱いません。公式CLI本体は同梱しません。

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

- SQLiteを使う場合、承認されたローカルツールの実行直前に `tool_dispatch_attempts` へ記録します。記録に失敗すると処理を停止します。各結果とタスクの状態はツールごとに保存します。実行直前の記録だけでは完了を確認できないため、`calling` のまま中断された操作を自動再実行しません。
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

### Slackアダプター（Rust API）

`plugins::platforms::slack` で認証済みのSlackイベントを処理できます。ネットワーク接続、署名検証、本人と外部アカウントのひも付けは行いません。未検証のHTTP本文を直接渡さないでください。

1. ホストが認証した導入先のIDを `SlackAdapter::new` に渡します。メッセージは `message_sender`、スラッシュコマンドは `slash_sender` で送信者を抽出します。Slack Connectでは導入先と発言者の所属先が異なる場合があります。導入先が1件の場合は、イベント内の候補が一致しなくてもその導入先に振り分けます。この判定は本人確認には使えません。
2. ホストが送信した承認カードのメッセージ時刻を `Sender::approval_card` に指定します。ホストが保持するカードと受信側を操作ごとに対応付けます。依頼者に限定する場合は `{"approvers":[]}` と管理者なしの設定を使います。
3. 検証済みのボタン操作を `handle_approval_action` に渡します。ワークスペース、チャンネル、メッセージ時刻、回答者の権限を確認し、最初の有効な回答だけを返します。既存のボタンIDを受け付けます。承認待ちの期限切れや通信失敗時は呼び出し元で拒否してください。

[テスト例](tests/slack_adapter.rs) では外部通信を行わず、承認結果を `Gate` に渡してタスクを更新しています。

Slackアプリのマニフェストは `amateras slack manifest` で標準出力に生成します。`--slashes-only` でスラッシュコマンドだけを確認でき、`--write` で `~/.amateras/slack-manifest.json` に保存できます。Slackへの送信は行いません。

### A2A、Teams、Google Chat、LINE（Rust API）

`plugins::platforms` に各アダプターを収録しています。HTTPサーバーの起動、署名・トークンの検証、外部サービスへの送信にはホスト側の実装が必要です。アダプターの登録だけでは接続を開始しません。

- A2A は `adapter::Adapter::handle` に送信元情報とJSON-RPC本文を渡します。タスクの参照範囲はエージェント、テナント、認証した送信元ごとに分かれます。タスク状態はプロセス内に保持します。`Journal::open()` を設定すると、送信元を照合して `~/.amateras/a2a_conversations` に秘匿処理後の発話を平文で保存します。
- Teams は受信イベントと承認カード、Google Chat はスレッドと個別OAuth、LINE はWebhookの重複排除と返信・プッシュ送信を扱います。各サービスの検証処理と許可対象を設定してから使ってください。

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
| [deadline](agent/deadline.rs) | [`agent/deadline.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/deadline.py) | 1.0.6 | 一部対応 | 期限管理と処理の中止 |
| [empty_response_guard](agent/empty_response_guard.rs) | [`agent/empty_response_guard.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/empty_response_guard.py) | 1.0.6 | 一部対応 | 空応答の続行判定 |
| [lsp/__init__](agent/lsp/__init__.rs) | [`agent/lsp/__init__.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/__init__.py) | 1.0.6 | 一部対応 | プロファイル別サービス管理 |
| [lsp/check](agent/lsp/check.rs) | [`agent/lsp/check.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/check.py) | 1.0.6 | 一部対応 | 書き込み後の即時診断と遅延通知 |
| [lsp/cli](agent/lsp/cli.rs) | [`agent/lsp/cli.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/cli.py) | 1.0.6 | 一部対応 | 言語サーバー操作計画 |
| [lsp/client](agent/lsp/client.rs) | [`agent/lsp/client.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/client.py) | 1.0.6 | 一部対応 | 初期化・文書同期と診断管理。通信はホスト側 |
| [lsp/compat](agent/lsp/compat.rs) | [`agent/lsp/compat.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/compat.py) | 1.0.6 | 一部対応 | JSONCとサーバー設定の互換処理 |
| [lsp/deferred](agent/lsp/deferred.rs) | [`agent/lsp/deferred.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/deferred.py) | 1.0.6 | 一部対応 | セッション別の診断キューと外部変更判定 |
| [lsp/edit_check](agent/lsp/edit_check.rs) | [`agent/lsp/edit_check.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/edit_check.py) | 1.0.6 | 一部対応 | 編集前後の診断差分と同一ファイルの直列処理 |
| [lsp/eventlog](agent/lsp/eventlog.rs) | [`agent/lsp/eventlog.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/eventlog.py) | 1.0.6 | 一部対応 | 初回通知判定とパス短縮 |
| [lsp/install](agent/lsp/install.rs) | [`agent/lsp/install.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/install.py) | 1.0.6 | 一部対応 | 導入計画の組み立て。自動インストールなし |
| [lsp/manager](agent/lsp/manager.rs) | [`agent/lsp/manager.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/manager.py) | 1.0.6 | 一部対応 | 信頼範囲・再試行とアイドル管理 |
| [lsp/noise](agent/lsp/noise.rs) | [`agent/lsp/noise.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/noise.py) | 1.0.6 | 一部対応 | 診断ノイズ抑制。Python構文は簡易判定 |
| [lsp/protocol](agent/lsp/protocol.rs) | [`agent/lsp/protocol.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/protocol.py) | 1.0.6 | 一部対応 | 同期JSON-RPCフレーム |
| [lsp/range_shift](agent/lsp/range_shift.rs) | [`agent/lsp/range_shift.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/range_shift.py) | 1.0.6 | 一部対応 | 挿入・削除後の診断位置補正 |
| [lsp/reporter](agent/lsp/reporter.rs) | [`agent/lsp/reporter.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/reporter.py) | 1.0.6 | 一部対応 | 診断の整形と切り詰め |
| [lsp/servers](agent/lsp/servers.rs) | [`agent/lsp/servers.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/servers.py) | 1.0.6 | 一部対応 | サーバー定義と言語判定 |
| [lsp/sync_diagnostics](agent/lsp/sync_diagnostics.rs) | [`agent/lsp/sync_diagnostics.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/sync_diagnostics.py) | 1.0.6 | 一部対応 | 同期診断リクエスト変換 |
| [lsp/workspace](agent/lsp/workspace.rs) | [`agent/lsp/workspace.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/lsp/workspace.py) | 1.0.6 | 一部対応 | 作業ルート探索と信頼判定 |
| [Slack送信者と承認](plugins/platforms/slack/adapter.rs) | [plugins/platforms/slack/adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter.py) | 1.0.6 | 一部対応 | 導入先の判定、メッセージ・スラッシュコマンドの送信者、承認カードの回答。通信は含まない |
| [添付の帰属](plugins/platforms/slack/adapter_authorship.rs) | [plugins/platforms/slack/adapter_authorship.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_authorship.py) | 1.0.6 | 一部対応 | 転送・他人のアップロードの区別、表示ラベル。本文中の参照処理は未対応 |
| [Slack設定](plugins/platforms/slack/adapter_config_readers.rs) | [plugins/platforms/slack/adapter_config_readers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_config_readers.py) | 1.0.6 | 一部対応 | ローカル設定のフラグとチャンネル集合、代替値の選択 |
| [転送ファイル](plugins/platforms/slack/adapter_forwarded.rs) | [plugins/platforms/slack/adapter_forwarded.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_forwarded.py) | 1.0.6 | 一部対応 | 転送とリンクの区別、ファイルIDの重複排除、添付表示。本文描画は未対応 |
| [画像の一括処理](plugins/platforms/slack/adapter_image_batch.rs) | [plugins/platforms/slack/adapter_image_batch.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_image_batch.py) | 1.0.6 | 一部対応 | 許可済みファイル・画像データの整列と代替テキスト。取得・送信は呼び出し元が担当 |
| [コマンド実行順](plugins/platforms/slack/adapter_slash_lane.rs) | [plugins/platforms/slack/adapter_slash_lane.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_slash_lane.py) | 1.0.6 | 一部対応 | 同一キー内の受付順、キャンセル時の解放。同期処理用 |
| [コマンド解析](plugins/platforms/slack/adapter_slash_payload.rs) | [plugins/platforms/slack/adapter_slash_payload.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_slash_payload.py) | 1.0.6 | 一部対応 | コマンド本文とスレッドの抽出。登録済みコマンド一覧は呼び出し元が提供 |
| [非公開返信](plugins/platforms/slack/adapter_slash_reply.rs) | [plugins/platforms/slack/adapter_slash_reply.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_slash_reply.py) | 1.0.6 | 一部対応 | 返信先とDM初回置換の期限判定。応答URLへの送信は未対応 |
| [SlackのファイルURL](plugins/platforms/slack/file_urls.rs) | [plugins/platforms/slack/file_urls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/file_urls.py) | 1.0.6 | 一部対応 | HTTPSのホストとパスを検査。443以外のポート、ユーザー情報、多重符号化は拒否 |
| [Slack環境設定](plugins/platforms/slack/gateway_env.rs) | [plugins/platforms/slack/gateway_env.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/gateway_env.py) | 1.0.6 | 一部対応 | Bot設定とホームチャンネルの反映。チャンネル変更時に旧利用者情報を破棄 |
| [Slack送信先](plugins/platforms/slack/send_targets.rs) | [plugins/platforms/slack/send_targets.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/send_targets.py) | 1.0.6 | 一部対応 | チャンネル、スレッド、ユーザーIDとメンションの解析。名前解決は未対応 |
| [会話の利用者識別](gateway/session_identity.rs) | [gateway/session_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_identity.py) | 1.0.6 | 一部対応 | 認証済み利用者の識別子とプロファイルの復元。認証自体はホストが担当 |
| [会話のモデル経路](gateway/session_route_identity.rs) | [gateway/session_route_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_route_identity.py) | 1.0.6 | 一部対応 | 名前付き接続先とモデル経路の比較。外部レジストリは未接続 |
| [送信先の共通設定](gateway/platforms/send_targets.rs) | [gateway/platforms/send_targets.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/send_targets.py) | 1.0.6 | 一部対応 | 単発送信の設定と空入力検査。汎用パターン解析は未対応 |
| [接続先URLの比較](hermes_cli/route_identity.rs) | [hermes_cli/route_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_cli/route_identity.py) | 1.0.6 | 一部対応 | 既定ポート、IPv6、クエリなどの正規化。接続許可の判定には使わない |
| [Gateway HTTP](gateway/platforms/api_server.rs) | [`gateway/platforms/api_server.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server.py) | 1.0.6 | 一部対応 | ローカルHTTP、単一のBearerキー、承認回答、承認要求と終了イベントのSSE |
| [Gateway再送判定](gateway/platforms/api_server_run_idempotency.rs) | [`gateway/platforms/api_server_run_idempotency.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_run_idempotency.py) | 1.0.6 | 一部対応 | SQLiteで実行前に予約。単一プロセス・自動削除なし |
| [Gateway Runs](gateway/platforms/api_server_runs.rs) | [`gateway/platforms/api_server_runs.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_runs.py) | 1.0.6 | 一部対応 | テキスト入力、HTTP 202の応答形式、終了状態の判定。実行ID照会と再起動後の重複排除に対応 |
| [外部CLI経由の推論](claude-subscription-directsdk/directsdk.rs) | [directsdk.py](https://github.com/NousResearch/hermes-official-plugins/blob/1b6b4148f3c6d11617caa9bca7b5ad634cba7df6/claude-subscription-directsdk/directsdk.py) · [MIT](notices/Claude-Subscription-DirectSDK.txt) | 0.5.12 | 一部対応 | 明示選択・履歴の応答確認とインライン画像の形式判定。HTTP中継は対象外。完了済みツール履歴を照合して再生。新規ツール実行、画像添付UIは未対応 |
| [エージェントの状態](run_agent.rs) | [`run_agent.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/run_agent.py) | 1.0.6 | 一部対応 | 通常はメモリ内で保持。セッションIDを指定すると履歴とタスクを保存 |
| [会話ループ](agent/conversation_loop.rs) | [`agent/conversation_loop.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_loop.py) | 1.0.6 | 一部対応 | ツールを順番に実行し、結果を次の要求に含める。明示的な圧縮と上限超過時の再試行に対応。並列ツール実行は未対応 |
| [anthropic_adapter](agent/anthropic_adapter.rs) | [`agent/anthropic_adapter.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/anthropic_adapter.py) | 1.0.6 | 一部対応 | 要求パラメーター組み立て・使用量補正。SDK通信なし |
| [anthropic_credentials](agent/anthropic_credentials.rs) | [`agent/anthropic_credentials.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/anthropic_credentials.py) | 1.0.6 | 一部対応 | APIキー形式と明示設定の判定。認証中継なし |
| [anthropic_endpoints](agent/anthropic_endpoints.rs) | [`agent/anthropic_endpoints.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/anthropic_endpoints.py) | 1.0.6 | 一部対応 | 接続先の分類のみ |
| [anthropic_message_convert](agent/anthropic_message_convert.rs) | [`agent/anthropic_message_convert.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/anthropic_message_convert.py) | 1.0.6 | 一部対応 | メッセージ・ツール定義の変換。SVG変換なし |
| [anthropic_thinking_policy](agent/anthropic_thinking_policy.rs) | [`agent/anthropic_thinking_policy.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/anthropic_thinking_policy.py) | 1.0.6 | 一部対応 | モデルごとの思考設定 |
| [anthropic_thinking_replay](agent/anthropic_thinking_replay.rs) | [`agent/anthropic_thinking_replay.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/anthropic_thinking_replay.py) | 1.0.6 | 一部対応 | 署名付き履歴と拒否履歴の照合。保存先は呼び出し側が指定 |
| [api_error_summary](agent/api_error_summary.rs) | [`agent/api_error_summary.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/api_error_summary.py) | 1.0.6 | 一部対応 | エラー要約。機密情報の除去処理は外部から指定 |
| [bounded_response](agent/bounded_response.rs) | [`agent/bounded_response.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/bounded_response.py) | 1.0.6 | 一部対応 | エラー本文のサイズ・時間制限 |
| [chat_completion_headers](agent/chat_completion_headers.rs) | [`agent/chat_completion_headers.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/chat_completion_headers.py) | 1.0.6 | 一部対応 | 通常要求のみ転送。Nous向けの課金ヘッダー取得は除外 |
| [chat_completion_helpers](agent/chat_completion_helpers.rs) | [`agent/chat_completion_helpers.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/chat_completion_helpers.py) | 1.0.6 | 一部対応 | ストリームの復元・不完全なツール呼び出しの破棄 |
| [chat_completion_helpers_tool_calls](agent/chat_completion_helpers_tool_calls.rs) | [`agent/chat_completion_helpers_tool_calls.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/chat_completion_helpers_tool_calls.py) | 1.0.6 | 一部対応 | 分割引数・同一インデックスの呼び出し復元 |
| [chat_completion_local](agent/chat_completion_local.rs) | [`agent/chat_completion_local.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/chat_completion_local.py) | 1.0.6 | 一部対応 | ループバックの判定 |
| [chat_completion_nonstream](agent/chat_completion_nonstream.rs) | [`agent/chat_completion_nonstream.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/chat_completion_nonstream.py) | 1.0.6 | 一部対応 | 非ストリーミング要求の制御。通信は呼び出し側が提供 |
| [chat_completion_stream_monitor](agent/chat_completion_stream_monitor.rs) | [`agent/chat_completion_stream_monitor.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/chat_completion_stream_monitor.py) | 1.0.6 | 一部対応 | ストリームの進行監視 |
| [chat_completion_wait_notice](agent/chat_completion_wait_notice.rs) | [`agent/chat_completion_wait_notice.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/chat_completion_wait_notice.py) | 1.0.6 | 一部対応 | 応答待ち通知 |
| [error_classifier](agent/error_classifier.rs) | [`agent/error_classifier.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/error_classifier.py) | 1.0.6 | 一部対応 | 通信障害・制限・拒否の分類 |
| [error_classifier_missing_model](agent/error_classifier_missing_model.rs) | [`agent/error_classifier_missing_model.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/error_classifier_missing_model.py) | 1.0.6 | 一部対応 | モデル未検出の判定 |
| [error_surface](agent/error_surface.rs) | [`agent/error_surface.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/error_surface.py) | 1.0.6 | 一部対応 | エラーの表示判定 |
| [errors](agent/errors.rs) | [`agent/errors.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/errors.py) | 1.0.6 | 一部対応 | エラー種別 |
| [fallback_cooldown](agent/fallback_cooldown.rs) | [`agent/fallback_cooldown.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/fallback_cooldown.py) | 1.0.6 | 一部対応 | 経路別の待機期限 |
| [fallback_notice](agent/fallback_notice.rs) | [`agent/fallback_notice.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/fallback_notice.py) | 1.0.6 | 一部対応 | 切り替え通知の作成 |
| [header_merge](agent/header_merge.rs) | [`agent/header_merge.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/header_merge.py) | 1.0.6 | 一部対応 | ヘッダーの統合 |
| [history_commentary](agent/history_commentary.rs) | [`agent/history_commentary.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/history_commentary.py) | 1.0.6 | 一部対応 | 履歴の補足文と表示用データの抽出 |
| [message_sanitization](agent/message_sanitization.rs) | [`agent/message_sanitization.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/message_sanitization.py) | 1.0.6 | 一部対応 | 呼び出しIDと履歴の整合。モデル別の推論経路は未接続 |
| [reasoning_carriers](agent/reasoning_carriers.rs) | [`agent/reasoning_carriers.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/reasoning_carriers.py) | 1.0.6 | 一部対応 | 推論ブロックの分類 |
| [reasoning_promotion](agent/reasoning_promotion.rs) | [`agent/reasoning_promotion.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/reasoning_promotion.py) | 1.0.6 | 一部対応 | 推論から回答への昇格判定 |
| [repetition_guard](agent/repetition_guard.rs) | [`agent/repetition_guard.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/repetition_guard.py) | 1.0.6 | 一部対応 | 過剰な繰り返しの検出 |
| [retry_utils](agent/retry_utils.rs) | [`agent/retry_utils.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/retry_utils.py) | 1.0.6 | 一部対応 | Retry-Afterの秒数・GMT日時とバックオフ計算 |
| [stream_delivery](agent/stream_delivery.rs) | [`agent/stream_delivery.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/stream_delivery.py) | 1.0.6 | 一部対応 | 引き継ぎ文の一時保留と表示制御 |
| [stream_diag](agent/stream_diag.rs) | [`agent/stream_diag.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/stream_diag.py) | 1.0.6 | 一部対応 | ストリーム診断と処理時刻の記録 |
| [stream_max_lifetime](agent/stream_max_lifetime.rs) | [`agent/stream_max_lifetime.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/stream_max_lifetime.py) | 1.0.6 | 一部対応 | 試行ごとの最大ストリーム時間 |
| [stream_single_writer](agent/stream_single_writer.rs) | [`agent/stream_single_writer.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/stream_single_writer.py) | 1.0.6 | 一部対応 | 書き込み元の世代管理 |
| [think_scrubber](agent/think_scrubber.rs) | [`agent/think_scrubber.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/think_scrubber.py) | 1.0.6 | 一部対応 | 思考タグ除去。XML判定は簡易対応 |
| [tool_call_batches](agent/tool_call_batches.rs) | [`agent/tool_call_batches.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_call_batches.py) | 1.0.6 | 一部対応 | 複数呼び出しの分割とネイティブIDの同期。実行処理とは分離 |
| [turn_final_response](agent/turn_final_response.rs) | [`agent/turn_final_response.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_final_response.py) | 1.0.6 | 一部対応 | 最終応答の表示と引き継ぎ判定 |
| [turn_response_check](agent/turn_response_check.rs) | [`agent/turn_response_check.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_response_check.py) | 1.0.6 | 一部対応 | 終了理由と空応答の判定 |
| [turn_response_intake](agent/turn_response_intake.rs) | [`agent/turn_response_intake.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_response_intake.py) | 1.0.6 | 一部対応 | 表示テキストの抽出。思考ブロックを除外 |
| [turn_retry_receipt](agent/turn_retry_receipt.rs) | [`agent/turn_retry_receipt.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_retry_receipt.py) | 1.0.6 | 一部対応 | 再試行結果・破棄文字数・待機時間の記録 |
| [turn_retry_state](agent/turn_retry_state.rs) | [`agent/turn_retry_state.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_retry_state.py) | 1.0.6 | 一部対応 | 再試行フラグ・経路ごとの回数 |
| [interrupt_compat](agent/interrupt_compat.rs) | [`agent/interrupt_compat.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/interrupt_compat.py) | 1.0.6 | 一部対応 | 中断要求の互換処理 |
| [interrupt_control](agent/interrupt_control.rs) | [`agent/interrupt_control.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/interrupt_control.py) | 1.0.6 | 一部対応 | 世代ごとの中断・訂正要求管理 |
| [interrupt_scope](agent/interrupt_scope.rs) | [`agent/interrupt_scope.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/interrupt_scope.py) | 1.0.6 | 一部対応 | 中断範囲の登録と解除 |
| [iteration_budget](agent/iteration_budget.rs) | [`agent/iteration_budget.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/iteration_budget.py) | 1.0.6 | 一部対応 | ターン内のモデル呼び出し上限 |
| [tool_attempts](agent/tool_attempts.rs) | [`agent/tool_attempts.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_attempts.py) | 1.0.6 | 一部対応 | 実行直前の記録と失敗時の停止 |
| [tool_batch_publication](agent/tool_batch_publication.rs) | [`agent/tool_batch_publication.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_batch_publication.py) | 1.0.6 | 一部対応 | 並列処理結果の順序制御。永続化は呼び出し側が指定 |
| [tool_dispatch_evidence](agent/tool_dispatch_evidence.rs) | [`agent/tool_dispatch_evidence.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_dispatch_evidence.py) | 1.0.6 | 一部対応 | 中断・実行記録失敗時の拒否 |
| [tool_dispatch_helpers](agent/tool_dispatch_helpers.rs) | [`agent/tool_dispatch_helpers.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_dispatch_helpers.py) | 1.0.6 | 一部対応 | パス競合と並列実行の可否判定 |
| [tool_executor_deadline](agent/tool_executor_deadline.rs) | [`agent/tool_executor_deadline.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_executor_deadline.py) | 1.0.6 | 一部対応 | 宣言された実行期限の下限 |
| [tool_guardrails](agent/tool_guardrails.rs) | [`agent/tool_guardrails.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_guardrails.py) | 1.0.6 | 一部対応 | ツール無効時の履歴のテキスト変換 |
| [tool_history_as_text](agent/tool_history_as_text.rs) | [`agent/tool_history_as_text.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_history_as_text.py) | 1.0.6 | 一部対応 | 同一処理・失敗の反復検出と制限 |
| [turn_author](agent/turn_author.rs) | [`agent/turn_author.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_author.py) | 1.0.6 | 一部対応 | ターン作成者の選択 |
| [turn_empty_response](agent/turn_empty_response.rs) | [`agent/turn_empty_response.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_empty_response.py) | 1.0.6 | 一部対応 | 空応答時の回復判定。再推論は未接続 |
| [turn_finalizer](agent/turn_finalizer.rs) | [`agent/turn_finalizer.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_finalizer.py) | 1.0.6 | 一部対応 | 終了理由と最終応答の選択 |
| [turn_finite_completions](agent/turn_finite_completions.rs) | [`agent/turn_finite_completions.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_finite_completions.py) | 1.0.6 | 一部対応 | 有限プロセスの完了待ち |
| [turn_identity_projection](agent/turn_identity_projection.rs) | [`agent/turn_identity_projection.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_identity_projection.py) | 1.0.6 | 一部対応 | 履歴圧縮後の識別子の保全 |
| [turn_interrupt_exit](agent/turn_interrupt_exit.rs) | [`agent/turn_interrupt_exit.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_interrupt_exit.py) | 1.0.6 | 一部対応 | 中断時の応答と保存の手順 |
| [turn_lineage](agent/turn_lineage.rs) | [`agent/turn_lineage.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_lineage.py) | 1.0.6 | 一部対応 | ターンの親子関係 |
| [turn_liveness](agent/turn_liveness.rs) | [`agent/turn_liveness.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_liveness.py) | 1.0.6 | 一部対応 | 無応答監視と休止時間の控除 |
| [turn_loop_errors](agent/turn_loop_errors.rs) | [`agent/turn_loop_errors.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_loop_errors.py) | 1.0.6 | 一部対応 | 例外時の未応答ツールの補完 |
| [turn_observer_lifecycle](agent/turn_observer_lifecycle.rs) | [`agent/turn_observer_lifecycle.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_observer_lifecycle.py) | 1.0.6 | 一部対応 | 監視開始と終了時の通知 |
| [turn_overflow](agent/turn_overflow.rs) | [`agent/turn_overflow.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_overflow.py) | 1.0.6 | 一部対応 | 入力上限超過時の圧縮・縮小判定 |
| [turn_recovery](agent/turn_recovery.rs) | [`agent/turn_recovery.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_recovery.py) | 1.0.6 | 一部対応 | 応答検証と復旧経路の判定 |
| [turn_recovery_autorecover](agent/turn_recovery_autorecover.rs) | [`agent/turn_recovery_autorecover.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_recovery_autorecover.py) | 1.0.6 | 一部対応 | 再接続待機時間と復旧回数の制限 |
| [turn_recovery_codex](agent/turn_recovery_codex.rs) | [`agent/turn_recovery_codex.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_recovery_codex.py) | 1.0.6 | 一部対応 | Codexのエラー復旧判定 |
| [turn_stop_gates](agent/turn_stop_gates.rs) | [`agent/turn_stop_gates.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_stop_gates.py) | 1.0.6 | 一部対応 | 終了前の完了・検証待ちの判定 |
| [turn_summary](agent/turn_summary.rs) | [`agent/turn_summary.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_summary.py) | 1.0.6 | 一部対応 | ツールごとの実行概要 |
| [turn_surface_tools](agent/turn_surface_tools.rs) | [`agent/turn_surface_tools.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_surface_tools.py) | 1.0.6 | 一部対応 | ターン限定のツール定義 |
| [turn_tool_round](agent/turn_tool_round.rs) | [`agent/turn_tool_round.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_tool_round.py) | 1.0.6 | 一部対応 | 実行前記録・結果ごとの保存。ローカルツールを順次実行 |
| [turn_tool_tally](agent/turn_tool_tally.rs) | [`agent/turn_tool_tally.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_tool_tally.py) | 1.0.6 | 一部対応 | 実行試行数・拒否・未保存の集計 |
| [turn_tool_validation](agent/turn_tool_validation.rs) | [`agent/turn_tool_validation.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_tool_validation.py) | 1.0.6 | 一部対応 | 呼び出しIDの補完・重複回避と引数検証 |
| [turn_truncation](agent/turn_truncation.rs) | [`agent/turn_truncation.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_truncation.py) | 1.0.6 | 一部対応 | 途中で切れた応答の再構成と継続可否 |
| [turn_wait_evidence](agent/turn_wait_evidence.rs) | [`agent/turn_wait_evidence.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_wait_evidence.py) | 1.0.6 | 一部対応 | 待機状態の記録と解除 |
| [activity_tracking](agent/activity_tracking.rs) | [`agent/activity_tracking.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/activity_tracking.py) | 1.0.6 | 一部対応 | セッション活動時刻と表示ラベルの更新 |
| [agent_runtime_helpers](agent/agent_runtime_helpers.rs) | [`agent/agent_runtime_helpers.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_runtime_helpers.py) | 1.0.6 | 一部対応 | 思考専用行の除去・ユーザー入力の結合とキャッシュ設定 |
| [agent_runtime_helpers_dead_connections](agent/agent_runtime_helpers_dead_connections.rs) | [`agent/agent_runtime_helpers_dead_connections.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_runtime_helpers_dead_connections.py) | 1.0.6 | 一部対応 | 切断済みソケット判定。非ブロッキング接続を使うホスト向け |
| [agent_runtime_helpers_placeholders](agent/agent_runtime_helpers_placeholders.rs) | [`agent/agent_runtime_helpers_placeholders.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_runtime_helpers_placeholders.py) | 1.0.6 | 一部対応 | 中断応答の非表示行 |
| [api_request_hooks](agent/api_request_hooks.rs) | [`agent/api_request_hooks.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/api_request_hooks.py) | 1.0.6 | 一部対応 | APIフック用データの機密項目除去とサイズ制限 |
| [aux_accounting](agent/aux_accounting.rs) | [`agent/aux_accounting.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/aux_accounting.py) | 1.0.6 | 一部対応 | 補助要求の使用量集計 |
| [auxiliary_call_outcome](agent/auxiliary_call_outcome.rs) | [`agent/auxiliary_call_outcome.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_call_outcome.py) | 1.0.6 | 一部対応 | 補助要求の成否・終了状態 |
| [auxiliary_error_policy](agent/auxiliary_error_policy.rs) | [`agent/auxiliary_error_policy.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_error_policy.py) | 1.0.6 | 一部対応 | 補助要求の失敗分類 |
| [auxiliary_rate_limit_backoff](agent/auxiliary_rate_limit_backoff.rs) | [`agent/auxiliary_rate_limit_backoff.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_rate_limit_backoff.py) | 1.0.6 | 一部対応 | 補助要求の再試行待機時間の計算 |
| [cache_bounds](agent/cache_bounds.rs) | [`agent/cache_bounds.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/cache_bounds.py) | 1.0.6 | 一部対応 | 期限切れと最古のキャッシュ項目の削除 |
| [frozen_value](agent/frozen_value.rs) | [`agent/frozen_value.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/frozen_value.py) | 1.0.6 | 一部対応 | JSON値を型付きの不変キーへ変換 |
| [inline_tool_executors](agent/inline_tool_executors.rs) | [`agent/inline_tool_executors.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/inline_tool_executors.py) | 1.0.6 | 一部対応 | ツールの実行経路選択と通知情報 |
| [primary_runtime_snapshot](agent/primary_runtime_snapshot.rs) | [`agent/primary_runtime_snapshot.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/primary_runtime_snapshot.py) | 1.0.6 | 一部対応 | 認証情報を含めずに経路の所有者を保存 |
| [prompt_cache_boundary](agent/prompt_cache_boundary.rs) | [`agent/prompt_cache_boundary.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_boundary.py) | 1.0.6 | 一部対応 | 安定したプロンプト接頭辞の最長一致 |
| [prompt_refresh](agent/prompt_refresh.rs) | [`agent/prompt_refresh.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_refresh.py) | 1.0.6 | 一部対応 | プロンプト再構築の世代管理 |
| [request_compat](agent/request_compat.rs) | [`agent/request_compat.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/request_compat.py) | 1.0.6 | 一部対応 | モデルごとの要求パラメーター選択 |
| [request_tool_rows](agent/request_tool_rows.rs) | [`agent/request_tool_rows.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/request_tool_rows.py) | 1.0.6 | 一部対応 | 送信用のツール署名・結果行の調整 |
| [tool_executor](agent/tool_executor.rs) | [`agent/tool_executor.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_executor.py) | 1.0.6 | 一部対応 | 並列実行の調整、順序付き結果保存。実行と中止はホストが提供 |
| [agent/memory_caller_scope](agent/memory_caller_scope.rs) | [agent/memory_caller_scope.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/memory_caller_scope.py) | 1.0.6 | 一部対応 | 記憶の参照元とプロファイルの照合 |
| [agent/memory_context](agent/memory_context.rs) | [agent/memory_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/memory_context.py) | 1.0.6 | 一部対応 | 履歴から記憶タグと表示情報を分離 |
| [agent/memory_cron_retention](agent/memory_cron_retention.rs) | [agent/memory_cron_retention.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/memory_cron_retention.py) | 1.0.6 | 一部対応 | 定期処理の応答保持の判定 |
| [agent/memory_delta](agent/memory_delta.rs) | [agent/memory_delta.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/memory_delta.py) | 1.0.6 | 一部対応 | 既知情報から記憶の差分生成 |
| [agent/memory_manager](agent/memory_manager.rs) | [agent/memory_manager.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/memory_manager.py) | 1.0.6 | 一部対応 | 記憶の復元と切替時の権限解除 |
| [agent/memory_manager_tools](agent/memory_manager_tools.rs) | [agent/memory_manager_tools.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/memory_manager_tools.py) | 1.0.6 | 一部対応 | 記憶ツール名の競合回避 |
| [agent/memory_provider](agent/memory_provider.rs) | [agent/memory_provider.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/memory_provider.py) | 1.0.6 | 一部対応 | 記憶の保存先と履歴参照の契約 |
| [agent/plugin_session_fork](agent/plugin_session_fork.rs) | [agent/plugin_session_fork.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/plugin_session_fork.py) | 1.0.6 | 一部対応 | セッション分岐時の再認可と取消 |
| [agent/prompt_cache_clock](agent/prompt_cache_clock.rs) | [agent/prompt_cache_clock.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_clock.py) | 1.0.6 | 一部対応 | キャッシュの観測時刻と有効期限 |
| [agent/prompt_cache_lifecycle/divergence](agent/prompt_cache_lifecycle/divergence.rs) | [agent/prompt_cache_lifecycle/divergence.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/divergence.py) | 1.0.6 | 一部対応 | 共通部分の変化の検知 |
| [agent/prompt_cache_lifecycle/economics](agent/prompt_cache_lifecycle/economics.rs) | [agent/prompt_cache_lifecycle/economics.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/economics.py) | 1.0.6 | 一部対応 | 処理量の比較。課金計算なし |
| [agent/prompt_cache_lifecycle/edge](agent/prompt_cache_lifecycle/edge.rs) | [agent/prompt_cache_lifecycle/edge.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/edge.py) | 1.0.6 | 一部対応 | 圧縮と退避の判定 |
| [agent/prompt_cache_lifecycle/in_flight](agent/prompt_cache_lifecycle/in_flight.rs) | [agent/prompt_cache_lifecycle/in_flight.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/in_flight.py) | 1.0.6 | 一部対応 | 処理中の世代照合 |
| [agent/prompt_cache_lifecycle/miss](agent/prompt_cache_lifecycle/miss.rs) | [agent/prompt_cache_lifecycle/miss.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/miss.py) | 1.0.6 | 一部対応 | キャッシュ不一致の原因分類 |
| [agent/prompt_cache_lifecycle/replay](agent/prompt_cache_lifecycle/replay.rs) | [agent/prompt_cache_lifecycle/replay.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/replay.py) | 1.0.6 | 一部対応 | 履歴の再利用条件 |
| [agent/prompt_cache_lifecycle/tier](agent/prompt_cache_lifecycle/tier.rs) | [agent/prompt_cache_lifecycle/tier.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/tier.py) | 1.0.6 | 一部対応 | 保持期間の切替 |
| [agent/prompt_cache_lifecycle/warmer](agent/prompt_cache_lifecycle/warmer.rs) | [agent/prompt_cache_lifecycle/warmer.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_lifecycle/warmer.py) | 1.0.6 | 一部対応 | 更新時期の観測。自動推論なし |
| [agent/prompt_cache_routes](agent/prompt_cache_routes.rs) | [agent/prompt_cache_routes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_routes.py) | 1.0.6 | 一部対応 | 経路ごとの保持期間の集計 |
| [agent/prompt_cache_scope](agent/prompt_cache_scope.rs) | [agent/prompt_cache_scope.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_cache_scope.py) | 1.0.6 | 一部対応 | 会話・分岐単位の範囲判定 |
| [agent/prompt_caching](agent/prompt_caching.rs) | [agent/prompt_caching.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/prompt_caching.py) | 1.0.6 | 一部対応 | キャッシュマーカーの整理 |
| [agent/runtime_session_child](agent/runtime_session_child.rs) | [agent/runtime_session_child.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/runtime_session_child.py) | 1.0.6 | 一部対応 | 子セッションの予約と制御 |
| [agent/runtime_session_lifecycle](agent/runtime_session_lifecycle.rs) | [agent/runtime_session_lifecycle.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/runtime_session_lifecycle.py) | 1.0.6 | 一部対応 | セッションの開始・終了・引継ぎ |
| [agent/runtime_session_store](agent/runtime_session_store.rs) | [agent/runtime_session_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/runtime_session_store.py) | 1.0.6 | 一部対応 | セッションの保存・復旧と重複抑止 |
| [agent/session_client_env](agent/session_client_env.rs) | [agent/session_client_env.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/session_client_env.py) | 1.0.6 | 一部対応 | クライアント環境の選別 |
| [agent/session_source](agent/session_source.rs) | [agent/session_source.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/session_source.py) | 1.0.6 | 一部対応 | セッションの出所判定 |
| [tools/mcp_tool_agent](tools/mcp_tool_agent.rs) | [tools/mcp_tool_agent.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp_tool_agent.py) | 1.0.6 | 一部対応 | MCPツール定義の更新・復元への転送 |
| [agent/delegation_backends](agent/delegation_backends.rs) | [agent/delegation_backends.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/delegation_backends.py) | 1.0.6 | 一部対応 | 委譲先の一覧とセッション別の切替 |
| [agent/delegation_context](agent/delegation_context.rs) | [agent/delegation_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/delegation_context.py) | 1.0.6 | 一部対応 | 子処理へのKanban所有権継承を防止 |
| [agent/delegation_provider](agent/delegation_provider.rs) | [agent/delegation_provider.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/delegation_provider.py) | 1.0.6 | 一部対応 | 委譲先の契約と経路の検査 |
| [agent/delegation_registry](agent/delegation_registry.rs) | [agent/delegation_registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/delegation_registry.py) | 1.0.6 | 一部対応 | 明示登録された委譲先の選択 |
| [agent/subagents/auto_resume](agent/subagents/auto_resume.rs) | [agent/subagents/auto_resume.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/auto_resume.py) | 1.0.6 | 一部対応 | 再開候補と再開可否の判定 |
| [agent/subagents/background](agent/subagents/background.rs) | [agent/subagents/background.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/background.py) | 1.0.6 | 一部対応 | バックグラウンド処理の状態 |
| [agent/subagents/batch](agent/subagents/batch.rs) | [agent/subagents/batch.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/batch.py) | 1.0.6 | 一部対応 | 子タスクの一括管理 |
| [agent/subagents/child_run](agent/subagents/child_run.rs) | [agent/subagents/child_run.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/child_run.py) | 1.0.6 | 一部対応 | 子処理の実行状態と結果 |
| [agent/subagents/config](agent/subagents/config.rs) | [agent/subagents/config.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/config.py) | 1.0.6 | 一部対応 | 子処理の並列数と制限 |
| [agent/subagents/continuation](agent/subagents/continuation.rs) | [agent/subagents/continuation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/continuation.py) | 1.0.6 | 一部対応 | 継続処理の条件 |
| [agent/subagents/dispatch_receipts](agent/subagents/dispatch_receipts.rs) | [agent/subagents/dispatch_receipts.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/dispatch_receipts.py) | 1.0.6 | 一部対応 | 実行の予約と二重送信防止 |
| [agent/subagents/effect_fence](agent/subagents/effect_fence.rs) | [agent/subagents/effect_fence.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/effect_fence.py) | 1.0.6 | 一部対応 | 実行済み処理の再送防止 |
| [agent/subagents/effect_occurrences](agent/subagents/effect_occurrences.rs) | [agent/subagents/effect_occurrences.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/effect_occurrences.py) | 1.0.6 | 一部対応 | 同一処理の発生記録 |
| [agent/subagents/live_log](agent/subagents/live_log.rs) | [agent/subagents/live_log.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/live_log.py) | 1.0.6 | 一部対応 | 実行中のログ管理 |
| [agent/subagents/output_schema](agent/subagents/output_schema.rs) | [agent/subagents/output_schema.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/output_schema.py) | 1.0.6 | 一部対応 | 結果形式の確認 |
| [agent/subagents/owner_identity](agent/subagents/owner_identity.rs) | [agent/subagents/owner_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/owner_identity.py) | 1.0.6 | 一部対応 | 実行所有者と世代の照合 |
| [agent/subagents/prefix_gate](agent/subagents/prefix_gate.rs) | [agent/subagents/prefix_gate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/prefix_gate.py) | 1.0.6 | 一部対応 | 共通入力の処理順序制御 |
| [agent/subagents/progress](agent/subagents/progress.rs) | [agent/subagents/progress.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/progress.py) | 1.0.6 | 一部対応 | 進捗の集約 |
| [agent/subagents/receipts](agent/subagents/receipts.rs) | [agent/subagents/receipts.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/receipts.py) | 1.0.6 | 一部対応 | 処理記録と状態の確認 |
| [agent/subagents/recovery_hints](agent/subagents/recovery_hints.rs) | [agent/subagents/recovery_hints.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/recovery_hints.py) | 1.0.6 | 一部対応 | 復旧条件の判定 |
| [agent/subagents/redaction](agent/subagents/redaction.rs) | [agent/subagents/redaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/redaction.py) | 1.0.6 | 一部対応 | 出力中の機密情報の除去 |
| [agent/subagents/registry](agent/subagents/registry.rs) | [agent/subagents/registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/registry.py) | 1.0.6 | 一部対応 | 子タスクの登録管理 |
| [agent/subagents/results](agent/subagents/results.rs) | [agent/subagents/results.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/results.py) | 1.0.6 | 一部対応 | 処理結果の集約 |
| [agent/subagents/resumable](agent/subagents/resumable.rs) | [agent/subagents/resumable.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/resumable.py) | 1.0.6 | 一部対応 | 再開可能な記録の選別 |
| [agent/subagents/routes](agent/subagents/routes.rs) | [agent/subagents/routes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/routes.py) | 1.0.6 | 一部対応 | 実行先の判定 |
| [agent/subagents/sessions](agent/subagents/sessions.rs) | [agent/subagents/sessions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/sessions.py) | 1.0.6 | 一部対応 | 子セッションの管理 |
| [agent/subagents/spawn](agent/subagents/spawn.rs) | [agent/subagents/spawn.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/spawn.py) | 1.0.6 | 一部対応 | 開始条件と権限の照合 |
| [agent/subagents/toolsets](agent/subagents/toolsets.rs) | [agent/subagents/toolsets.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/toolsets.py) | 1.0.6 | 一部対応 | 子処理に公開するツールの選別 |
| [agent/subagents/tuning](agent/subagents/tuning.rs) | [agent/subagents/tuning.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/tuning.py) | 1.0.6 | 一部対応 | 子処理の実行条件 |
| [agent/subagents/worker_ledger](agent/subagents/worker_ledger.rs) | [agent/subagents/worker_ledger.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/worker_ledger.py) | 1.0.6 | 一部対応 | 実行台帳への世代付き書き込み |
| [agent/subagents/worktree](agent/subagents/worktree.rs) | [agent/subagents/worktree.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/subagents/worktree.py) | 1.0.6 | 一部対応 | 作業ディレクトリの分離 |
| [agent/bedrock_adapter](agent/bedrock_adapter.rs) | [agent/bedrock_adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/bedrock_adapter.py) | 1.0.6 | 一部対応 | Converseのメッセージとツールの形式変換 |
| [agent/bedrock_service_tiers](agent/bedrock_service_tiers.rs) | [agent/bedrock_service_tiers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/bedrock_service_tiers.py) | 1.0.6 | 一部対応 | 経路ごとの処理モード判定 |
| [agent/codex_headers](agent/codex_headers.rs) | [agent/codex_headers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/codex_headers.py) | 1.0.6 | 一部対応 | Codex向けの非認証ヘッダー |
| [agent/codex_persistent_turn](agent/codex_persistent_turn.rs) | [agent/codex_persistent_turn.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/codex_persistent_turn.py) | 1.0.6 | 一部対応 | 継続ターンの状態と期限 |
| [agent/codex_responses_adapter](agent/codex_responses_adapter.rs) | [agent/codex_responses_adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/codex_responses_adapter.py) | 1.0.6 | 一部対応 | Codex応答形式とCLI入力の変換 |
| [agent/codex_runtime](agent/codex_runtime.rs) | [agent/codex_runtime.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/codex_runtime.py) | 1.0.6 | 一部対応 | スレッドの開始・再開リクエスト生成 |
| [agent/codex_runtime_history_seed](agent/codex_runtime_history_seed.rs) | [agent/codex_runtime_history_seed.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/codex_runtime_history_seed.py) | 1.0.6 | 一部対応 | 既存履歴を新しいスレッドに渡す際の整形 |
| [agent/codex_service_tiers](agent/codex_service_tiers.rs) | [agent/codex_service_tiers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/codex_service_tiers.py) | 1.0.6 | 一部対応 | 処理モードの選択、提供済みカタログからの永続推論対応判定と期限管理。認証取得・課金なし |
| [agent/transports/__init__](agent/transports/__init__.rs) | [agent/transports/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/__init__.py) | 1.0.6 | 一部対応 | 変換処理の登録とAPIモードの照会 |
| [agent/transports/anthropic](agent/transports/anthropic.rs) | [agent/transports/anthropic.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/anthropic.py) | 1.0.6 | 一部対応 | Anthropicの入力・出力とキャッシュ統計の変換 |
| [agent/transports/base](agent/transports/base.rs) | [agent/transports/base.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/base.py) | 1.0.6 | 一部対応 | モデルごとの形式変換インターフェース |
| [agent/transports/bedrock](agent/transports/bedrock.rs) | [agent/transports/bedrock.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/bedrock.py) | 1.0.6 | 一部対応 | Converseの結果と終了理由の正規化 |
| [agent/transports/chat_completions](agent/transports/chat_completions.rs) | [agent/transports/chat_completions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/chat_completions.py) | 1.0.6 | 一部対応 | チャット形式の要求・応答とツールID照合 |
| [agent/transports/codex](agent/transports/codex.rs) | [agent/transports/codex.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/codex.py) | 1.0.6 | 一部対応 | Codex向けの要求・応答の正規化 |
| [agent/transports/codex_app_server](agent/transports/codex_app_server.rs) | [agent/transports/codex_app_server.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/codex_app_server.py) | 1.0.6 | 一部対応 | ローカル通信の世代・応答期限管理 |
| [agent/transports/codex_app_server_session](agent/transports/codex_app_server_session.rs) | [agent/transports/codex_app_server_session.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/codex_app_server_session.py) | 1.0.6 | 一部対応 | Codexセッションの照合と復元 |
| [agent/transports/codex_event_projector](agent/transports/codex_event_projector.rs) | [agent/transports/codex_event_projector.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/codex_event_projector.py) | 1.0.6 | 一部対応 | 完了イベントの重複除去と履歴化 |
| [agent/transports/hermes_tools_mcp_server](agent/transports/hermes_tools_mcp_server.rs) | [agent/transports/hermes_tools_mcp_server.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/hermes_tools_mcp_server.py) | 1.0.6 | 一部対応 | 許可されたツールへのMCP要求の処理 |
| [agent/transports/types](agent/transports/types.rs) | [agent/transports/types.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/types.py) | 1.0.6 | 一部対応 | ツール呼び出しと使用量の共通型 |
| [agent/transports/video_read](agent/transports/video_read.rs) | [agent/transports/video_read.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/transports/video_read.py) | 1.0.6 | 一部対応 | 動画入力の形式検査 |
| [tool_snapshot](agent/tool_snapshot.rs) | [`agent/tool_snapshot.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/tool_snapshot.py) | 1.0.6 | 一部対応 | ツール定義の保持、許可済み定義の更新・取消とセッション別の復元 |
| [turn_api_call](agent/turn_api_call.rs) | [`agent/turn_api_call.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_api_call.py) | 1.0.6 | 一部対応 | API要求の検証と中断処理 |
| [turn_api_error](agent/turn_api_error.rs) | [`agent/turn_api_error.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_api_error.py) | 1.0.6 | 一部対応 | 応答エラーによる復旧方針。追加推論なし |
| [turn_api_request](agent/turn_api_request.rs) | [`agent/turn_api_request.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_api_request.py) | 1.0.6 | 一部対応 | 要求の構成と検証。標準入出力に接続 |
| [turn_context](agent/turn_context.rs) | [`agent/turn_context.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_context.py) | 1.0.6 | 一部対応 | ターンの入力とAPI用メッセージの構築 |
| [turn_explainers](agent/turn_explainers.rs) | [`agent/turn_explainers.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_explainers.py) | 1.0.6 | 一部対応 | 処理結果の説明文 |
| [turn_facade](agent/turn_facade.rs) | [`agent/turn_facade.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_facade.py) | 1.0.6 | 一部対応 | ターン開始・終了と排他処理 |
| [turn_facade_lease](agent/turn_facade_lease.rs) | [`agent/turn_facade_lease.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_facade_lease.py) | 1.0.6 | 一部対応 | セッション所有権の取得・更新・解放 |
| [turn_failure_copy](agent/turn_failure_copy.rs) | [`agent/turn_failure_copy.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_failure_copy.py) | 1.0.6 | 一部対応 | 失敗時の表示と再試行案内 |
| [turn_iteration_prep](agent/turn_iteration_prep.rs) | [`agent/turn_iteration_prep.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_iteration_prep.py) | 1.0.6 | 一部対応 | 反復開始と再試行時の準備 |
| [turn_preload](agent/turn_preload.rs) | [`agent/turn_preload.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_preload.py) | 1.0.6 | 一部対応 | 明示的な初期化と再利用 |
| [turn_request_assembly](agent/turn_request_assembly.rs) | [`agent/turn_request_assembly.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_request_assembly.py) | 1.0.6 | 一部対応 | モデル入力・ツール定義とトークン数推定 |
| [turn_scripted_prelude](agent/turn_scripted_prelude.rs) | [`agent/turn_scripted_prelude.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_scripted_prelude.py) | 1.0.6 | 一部対応 | 事前定義されたツール要求の処理 |
| [turn_usage](agent/turn_usage.rs) | [`agent/turn_usage.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/turn_usage.py) | 1.0.6 | 一部対応 | 応答の使用量とコンテキスト調整の判定 |
| [usage_pricing](agent/usage_pricing.rs) | [`agent/usage_pricing.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/usage_pricing.py) | 1.0.6 | 一部対応 | 入力・出力トークンの正規化。料金計算なし |
| [agent_init](agent/agent_init.rs) | [agent/agent_init.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init.py) | 1.0.6 | 一部対応 | セッション、反復予算、使用量の初期化。クライアント起動は対象外 |
| [agent_init_fallback](agent/agent_init_fallback.rs) | [agent/agent_init_fallback.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init_fallback.py) | 1.0.6 | 一部対応 | 許可したモデルへの切替候補を選択。切替時に旧認証状態を破棄 |
| [agent_init_memory_provider](agent/agent_init_memory_provider.rs) | [agent/agent_init_memory_provider.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init_memory_provider.py) | 1.0.6 | 一部対応 | メモリの再開条件と利用不可通知。組み込みメモリを維持 |
| [agent_init_ollama](agent/agent_init_ollama.rs) | [agent/agent_init_ollama.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init_ollama.py) | 1.0.6 | 一部対応 | ローカルモデルの明示設定・検出値・圧縮上限 |
| [agent_init_params](agent/agent_init_params.rs) | [agent/agent_init_params.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init_params.py) | 1.0.6 | 一部対応 | 初期化設定とGateway識別子の転記 |
| [agent_init_plugin_deps](agent/agent_init_plugin_deps.rs) | [agent/agent_init_plugin_deps.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init_plugin_deps.py) | 1.0.6 | 一部対応 | プラグイン依存関係の不足を環境別に通知 |
| [agent_init_session](agent/agent_init_session.rs) | [agent/agent_init_session.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/agent_init_session.py) | 1.0.6 | 一部対応 | セッションIDの公開範囲と読み取り専用ストアの判定 |
| [auxiliary_async_rebuild](agent/auxiliary_async_rebuild.rs) | [agent/auxiliary_async_rebuild.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_async_rebuild.py) | 1.0.6 | 一部対応 | 非同期クライアントの再構築に使う設定の抽出 |
| [auxiliary_client_registry](agent/auxiliary_client_registry.rs) | [agent/auxiliary_client_registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_client_registry.py) | 1.0.6 | 一部対応 | 登録済みクライアントの経路選択 |
| [auxiliary_codex_response](agent/auxiliary_codex_response.rs) | [agent/auxiliary_codex_response.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_codex_response.py) | 1.0.6 | 一部対応 | Codex応答の正規化 |
| [auxiliary_custom_credentials](agent/auxiliary_custom_credentials.rs) | [agent/auxiliary_custom_credentials.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_custom_credentials.py) | 1.0.6 | 一部対応 | エンドポイント別の資格情報の照合。外部コマンド実行なし |
| [auxiliary_fallback_recovery](agent/auxiliary_fallback_recovery.rs) | [agent/auxiliary_fallback_recovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_fallback_recovery.py) | 1.0.6 | 一部対応 | 代替モデルの復旧候補の判定。自動再送なし |
| [auxiliary_health](agent/auxiliary_health.rs) | [agent/auxiliary_health.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_health.py) | 1.0.6 | 一部対応 | 障害の隔離キーと待機時間 |
| [auxiliary_hooks](agent/auxiliary_hooks.rs) | [agent/auxiliary_hooks.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_hooks.py) | 1.0.6 | 一部対応 | 補助呼び出しごとのイベント通知と結果の整形 |
| [auxiliary_key_rotation](agent/auxiliary_key_rotation.rs) | [agent/auxiliary_key_rotation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_key_rotation.py) | 1.0.6 | 一部対応 | 対象が一致するローカル実行状態のキー更新 |
| [auxiliary_local_runtime](agent/auxiliary_local_runtime.rs) | [agent/auxiliary_local_runtime.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_local_runtime.py) | 1.0.6 | 一部対応 | 明示したローカルモデルの情報解決 |
| [auxiliary_managed_local](agent/auxiliary_managed_local.rs) | [agent/auxiliary_managed_local.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_managed_local.py) | 1.0.6 | 一部対応 | ローカル実行状態を短時間保持 |
| [auxiliary_openai_url](agent/auxiliary_openai_url.rs) | [agent/auxiliary_openai_url.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_openai_url.py) | 1.0.6 | 一部対応 | プロバイダーURLの検査と正規化 |
| [auxiliary_plugin_oauth](agent/auxiliary_plugin_oauth.rs) | [agent/auxiliary_plugin_oauth.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_plugin_oauth.py) | 1.0.6 | 一部対応 | 登録済みOAuthクライアントの照合。資格情報の中継なし |
| [auxiliary_profile_gates](agent/auxiliary_profile_gates.rs) | [agent/auxiliary_profile_gates.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_profile_gates.py) | 1.0.6 | 一部対応 | 補助プロファイルの推論パラメータ制御 |
| [auxiliary_reasoning_floor](agent/auxiliary_reasoning_floor.rs) | [agent/auxiliary_reasoning_floor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_reasoning_floor.py) | 1.0.6 | 一部対応 | 推論設定の最低値を記録。引き上げは明示承認時のみ |
| [auxiliary_stream_recovery](agent/auxiliary_stream_recovery.rs) | [agent/auxiliary_stream_recovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_stream_recovery.py) | 1.0.6 | 一部対応 | ストリーム再試行の可否判定。自動再送なし |
| [auxiliary_stream_watchdog](agent/auxiliary_stream_watchdog.rs) | [agent/auxiliary_stream_watchdog.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_stream_watchdog.py) | 1.0.6 | 一部対応 | ストリーム停止監視と呼び出し単位の中断 |
| [auxiliary_structured_output](agent/auxiliary_structured_output.rs) | [agent/auxiliary_structured_output.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_structured_output.py) | 1.0.6 | 一部対応 | 構造化出力の拒否を経路別に記録 |
| [auxiliary_task_config](agent/auxiliary_task_config.rs) | [agent/auxiliary_task_config.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_task_config.py) | 1.0.6 | 一部対応 | タスク設定の継承・循環検出・上書き可否 |
| [auxiliary_unavailable](agent/auxiliary_unavailable.rs) | [agent/auxiliary_unavailable.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_unavailable.py) | 1.0.6 | 一部対応 | 補助モデルの診断と待機時間 |
| [auxiliary_wire](agent/auxiliary_wire.rs) | [agent/auxiliary_wire.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/auxiliary_wire.py) | 1.0.6 | 一部対応 | 推論情報の送信用変換 |
| [model_metadata_auth](agent/model_metadata_auth.rs) | [agent/model_metadata_auth.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/model_metadata_auth.py) | 1.0.6 | 一部対応 | モデル情報取得時の認証範囲。秘密値を送信しない |
| [model_metadata_cache](agent/model_metadata_cache.rs) | [agent/model_metadata_cache.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/model_metadata_cache.py) | 1.0.6 | 一部対応 | メタデータのキャッシュと失効判定 |
| [model_metadata_http](agent/model_metadata_http.rs) | [agent/model_metadata_http.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/model_metadata_http.py) | 1.0.6 | 一部対応 | ループバックに限定したHTTP取得とオフライン制御 |
| [model_metadata_llamacpp](agent/model_metadata_llamacpp.rs) | [agent/model_metadata_llamacpp.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/model_metadata_llamacpp.py) | 1.0.6 | 一部対応 | llama.cppのコンテキスト情報 |
| [model_metadata_memo_bounds](agent/model_metadata_memo_bounds.rs) | [agent/model_metadata_memo_bounds.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/model_metadata_memo_bounds.py) | 1.0.6 | 一部対応 | エンドポイント別のキャッシュ上限と期限 |
| [model_metadata_memo_keys](agent/model_metadata_memo_keys.rs) | [agent/model_metadata_memo_keys.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/model_metadata_memo_keys.py) | 1.0.6 | 一部対応 | 秘密値を直接保持しないキャッシュキー |
| [model_metadata_token_memo](agent/model_metadata_token_memo.rs) | [agent/model_metadata_token_memo.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/model_metadata_token_memo.py) | 1.0.6 | 一部対応 | トークン見積もりのメモリ上限と所有者管理 |
| [会話ループ](agent/conversation_loop.rs) | [`agent/conversation_loop.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_loop.py) | 1.0.6 | 一部対応 | 終了理由を引き継ぎ、打ち切られたツール要求の実行を防止。思考タグを除いて回答を保存。並列実行・再試行・履歴圧縮は未対応 |
| [utils/atomic_rename](utils/atomic_rename.rs) | [utils/atomic_rename.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/atomic_rename.py) | 1.0.6 | 一部対応 | 既存ファイルを上書きしない公開。ハードリンク対応環境の通常ファイルに限定、移動中断時に旧名が残る場合あり |
| [utils/booleans](utils/booleans.rs) | [utils/booleans.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/booleans.py) | 1.0.6 | 対応 | 真偽値トークンと既定値、数値とNaNの取扱い |
| [utils/env](utils/env.rs) | [utils/env.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/env.py) | 1.0.6 | 一部対応 | 環境値とプロキシ表記の正規化。数値はASCIIとi64・f64、プロセス環境は変更しない |
| [utils/files](utils/files.rs) | [utils/files.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/files.py) | 1.0.6 | 一部対応 | 原子的書込、JSON、ファイル署名、権限と整理。YAML未対応、パターンは単一階層 |
| [utils/git](utils/git.rs) | [utils/git.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/git.py) | 1.0.6 | 一部対応 | 実行ファイル・引数・環境・期限を指定して実行。出力はUTF-8、タイムアウト時の子孫プロセス終了は未保証 |
| [utils/path_containment](utils/path_containment.rs) | [utils/path_containment.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/path_containment.py) | 1.0.6 | 一部対応 | 字句・実パスの配下判定。壊れたシンボリックリンクは拒否 |
| [utils/path_safety](utils/path_safety.rs) | [utils/path_safety.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/path_safety.py) | 1.0.6 | 一部対応 | 親ディレクトリと制御文字を検査。ルート外や解決不能なパスを拒否 |
| [utils/spill_safety](utils/spill_safety.rs) | [utils/spill_safety.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/spill_safety.py) | 1.0.6 | 一部対応 | 一時出力先の権限設定と排他作成。所有者確認はLinuxのprocfsに限定、UTF-8専用 |
| [utils/text](utils/text.rs) | [utils/text.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/text.py) | 1.0.6 | 一部対応 | ANSI制御シーケンスの除去。Unicodeタグ・表示用の追加処理は未対応 |
| [utils/unchanged_empty](utils/unchanged_empty.rs) | [utils/unchanged_empty.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/unchanged_empty.py) | 1.0.6 | 対応 | ファイル状態と60秒の期限で空読込を抑制。Windowsではキャッシュしない |
| [utils/url_safety](utils/url_safety.rs) | [utils/url_safety.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/url_safety.py) | 1.0.6 | 一部対応 | 明示的な許可設定、名前解決結果とリダイレクトの検査。実HTTP接続・設定読込は未対応、国際化ドメインは拒否 |
| [utils/urls](utils/urls.rs) | [utils/urls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/utils/urls.py) | 1.0.6 | 一部対応 | ホスト、パス、オリジンとサブドメインの照合。ASCIIのHTTP・HTTPSに限定 |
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
| [admissions](persistence/authority/admissions.rs) | [persistence/authority/admissions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/authority/admissions.py) | 1.0.6 | 一部対応 | 要求受入の型と判定。キューの保存・実行は未接続 |
| [bindings](persistence/authority/bindings.rs) | [persistence/authority/bindings.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/authority/bindings.py) | 1.0.6 | 一部対応 | セッションの割当と所有者に関する契約。DB実装は未対応 |
| [vocabulary](persistence/authority/vocabulary.rs) | [persistence/authority/vocabulary.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/authority/vocabulary.py) | 1.0.6 | 一部対応 | 受入時の要求識別と再試行用の入力整理。実DBとの連携は未対応 |
| [lineage](persistence/conversation/lineage.rs) | [persistence/conversation/lineage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/conversation/lineage.py) | 1.0.6 | 一部対応 | 圧縮後の履歴と親子関係の型・保存契約。DBへの接続は未対応 |
| [messages](persistence/conversation/messages.rs) | [persistence/conversation/messages.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/conversation/messages.py) | 1.0.6 | 一部対応 | 行の識別、追記、巻戻し、圧縮とメッセージ変換。保存契約全体のDB実装は未対応 |
| [search](persistence/conversation/search.rs) | [persistence/conversation/search.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/conversation/search.py) | 1.0.6 | 一部対応 | 検索条件・結果・索引再構築の契約。検索エンジンは未接続 |
| [sessions](persistence/conversation/sessions.rs) | [persistence/conversation/sessions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/conversation/sessions.py) | 1.0.6 | 一部対応 | セッション条件・タイトル・状態・履歴の変換と契約。対象外チャネルを除外、DB実装は一部のみ |
| [usage](persistence/conversation/usage.rs) | [persistence/conversation/usage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/conversation/usage.py) | 1.0.6 | 一部対応 | トークン集計と利用状況の保存・参照契約。集計DBと課金サービスの接続なし |
| [authority/coordination](persistence/authority/coordination.rs) | [persistence/authority/coordination.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/authority/coordination.py) | 1.0.6 | 一部対応 | 委任の上限・再試行、占有待ちと競合検査。実DB操作は未接続 |
| [authority/runtime](persistence/authority/runtime.rs) | [persistence/authority/runtime.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/authority/runtime.py) | 1.0.6 | 一部対応 | 設定変更14種の入力と再試行の識別、プロジェクト所属検査。実DB操作は未接続 |
| [authority/subagents](persistence/authority/subagents.rs) | [persistence/authority/subagents.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/authority/subagents.py) | 1.0.6 | 一部対応 | サブエージェント再開とキャンセル結果の判定、台帳の操作契約。実DB操作は未接続 |
| [gateway/hosted_rooms](persistence/gateway/hosted_rooms.rs) | [persistence/gateway/hosted_rooms.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/gateway/hosted_rooms.py) | 1.0.6 | 一部対応 | ルーム・複製・権限・添付の保存契約と識別子検査。壊れた権限情報では失効待ちを長めに設定。署名・通信・実DB接続は未対応 |
| [gateway/routing](persistence/gateway/routing.rs) | [persistence/gateway/routing.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/gateway/routing.py) | 1.0.6 | 一部対応 | 経路復旧の候補選択と保存契約。Telegram固有操作を除外、実DB操作は未接続 |
| [sqlite/__init__](persistence/sqlite/__init__.rs) | [persistence/sqlite/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/__init__.py) | 1.0.6 | 一部対応 | Rustの静的モジュールでSQLiteの公開名を登録。全リポジトリの登録は未完了 |
| [sqlite/_backend](persistence/sqlite/_backend.rs) | [persistence/sqlite/_backend.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_backend.py) | 1.0.6 | 一部対応 | プロファイル別の遅延接続、読取専用・再オープン・終了。Amaterasの保存形式に限定し、管理・修復機能は未接続 |
| [_state/keys](persistence/sqlite/_state/keys.rs) | [persistence/sqlite/_state/keys.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/keys.py) | 1.0.6 | 一部対応 | SQLiteのキー範囲、受入要求とプロファイルの識別。旧cron日時はASCII数字のみ |
| [_store/retirement](persistence/sqlite/conversation/_store/retirement.rs) | [persistence/sqlite/conversation/_store/retirement.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/retirement.py) | 1.0.6 | 一部対応 | 削除済みIDの衝突確認、完了結果の縮小。関連データの一括削除は未対応 |
| [_store/terminal](persistence/sqlite/conversation/_store/terminal.rs) | [persistence/sqlite/conversation/_store/terminal.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/terminal.py) | 1.0.6 | 対応 | 完了結果の重複回答を参照に変換し読込時に復元。既存の予約キーは退避 |
| [housekeeping/_settled_results](persistence/sqlite/housekeeping/_settled_results.rs) | [persistence/sqlite/housekeeping/_settled_results.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/_settled_results.py) | 1.0.6 | 一部対応 | 再試行期間と行・文字数の上限を考慮した完了結果の整理。既存の要求受付表を使用、定期実行は未接続 |
| [housekeeping/profile_identity](persistence/sqlite/housekeeping/profile_identity.rs) | [persistence/sqlite/housekeeping/profile_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/profile_identity.py) | 1.0.6 | 一部対応 | プロファイル名・保存パスの変更と経路削除をトランザクションで処理。対応表があるDBが対象、Telegram固有処理は除外 |
| [workers/_compression](persistence/sqlite/workers/_compression.rs) | [persistence/sqlite/workers/_compression.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/_compression.py) | 1.0.6 | 一部対応 | 圧縮と履歴操作のSQLite処理。未接続の操作は実装を注入する必要あり |
| [workers/_receipt](persistence/sqlite/workers/_receipt.rs) | [persistence/sqlite/workers/_receipt.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/_receipt.py) | 1.0.6 | 一部対応 | 送達記録の重複・順序・世代照合。実行管理層との接続は一部のみ |
| [workers/compaction](persistence/workers/compaction.rs) | [persistence/workers/compaction.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/compaction.py) | 1.0.6 | 一部対応 | 会話圧縮時のワーカー操作契約。実DBへの接続は未対応 |
| [workers/compression](persistence/workers/compression.rs) | [persistence/workers/compression.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/compression.py) | 1.0.6 | 一部対応 | 圧縮ペイロードと保存契約。入力を型で制限、DB処理は別実装 |
| [workers/compression_reads](persistence/workers/compression_reads.rs) | [persistence/workers/compression_reads.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/compression_reads.py) | 1.0.6 | 一部対応 | 圧縮前履歴と親子関係の参照契約。実DBへの接続は未対応 |
| [workers/delegations](persistence/workers/delegations.rs) | [persistence/workers/delegations.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/delegations.py) | 1.0.6 | 一部対応 | 委任先の分割、容量検査と操作契約。入力順を保持、DB処理は別実装 |
| [workers/executions](persistence/workers/executions.rs) | [persistence/workers/executions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/executions.py) | 1.0.6 | 一部対応 | 実行世代、所有者、子ワーカーの予約と検証。課金経路を除外、個別検証は呼出側で実施 |
| [workers/receipts](persistence/workers/receipts.rs) | [persistence/workers/receipts.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/receipts.py) | 1.0.6 | 一部対応 | ワーカーのツール送出記録と参照契約。実行経路との統合は未対応 |
| [workers/sessions](persistence/workers/sessions.rs) | [persistence/workers/sessions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/sessions.py) | 1.0.6 | 一部対応 | ワーカーによるセッション更新の契約。実DBへの接続は未対応 |
| [workers/vocabulary](persistence/workers/vocabulary.rs) | [persistence/workers/vocabulary.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/workers/vocabulary.py) | 1.0.6 | 一部対応 | ワーカーのメッセージ項目・行注釈・受領上限。RustのJSON型に制限 |
| [admin](persistence/core/admin.rs) | [persistence/core/admin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/admin.py) | 1.0.6 | 一部対応 | 保存管理・復旧の契約。現物の修復処理と対象外チャネルを除く |
| [aio](persistence/core/aio.rs) | [persistence/core/aio.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/aio.py) | 1.0.6 | 一部対応 | 非同期実行とキャンセル。列挙の実体化は明示指定、動的な型検査なし |
| [answering](persistence/core/answering.rs) | [persistence/core/answering.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/answering.py) | 1.0.6 | 一部対応 | クライアント待機状態を非同期処理と別スレッドへ引継ぎ。待機以外の文脈は対象外 |
| [artifacts](persistence/core/artifacts.rs) | [persistence/core/artifacts.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/artifacts.py) | 1.0.6 | 一部対応 | 履歴と要求ダンプの列挙・削除。保存先外への参照を防ぐためIDを単一ファイル名に制限 |
| [backend](persistence/core/backend.rs) | [persistence/core/backend.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/backend.py) | 1.0.6 | 一部対応 | プロファイルとリポジトリの接続契約。各バックエンドの実装は別途必要 |
| [canonical](persistence/core/canonical.rs) | [persistence/core/canonical.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/canonical.py) | 1.0.6 | 一部対応 | ソート済みJSONと数値表記の正規化。serde_jsonで表現できる値に対応 |
| [capabilities](persistence/core/capabilities.rs) | [persistence/core/capabilities.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/capabilities.py) | 1.0.6 | 対応 | バックエンドの対応機能10項目を型で表現。個々の機能の提供状況は実装に依存 |
| [context](persistence/core/context.rs) | [persistence/core/context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/context.py) | 1.0.6 | 一部対応 | 保存先を正規化し、表示名が違っても同一パスなら同一視。毎回再解決、UTF-8パス限定 |
| [conventions](persistence/core/conventions.rs) | [persistence/core/conventions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/conventions.py) | 1.0.6 | 一部対応 | 行の可視性と保存日時の検査。UTCオフセットは明示指定 |
| [errors](persistence/core/errors.rs) | [persistence/core/errors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/errors.py) | 1.0.6 | 一部対応 | 保存・復旧の失敗をRustの列挙型で表現。未提供画面への誘導を除外 |
| [fences](persistence/core/fences.rs) | [persistence/core/fences.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/fences.py) | 1.0.6 | 対応 | 権限・改訂・実行世代を別々の型で表現。非負の64ビット値 |
| [health](persistence/core/health.rs) | [persistence/core/health.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/health.py) | 1.0.6 | 対応 | 保存先の状態・初期化・読取検査の契約。検査実装はバックエンド側 |
| [identity](persistence/core/identity.rs) | [persistence/core/identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/identity.py) | 1.0.6 | 対応 | 識別子、ページ要求、継続位置と結果型。メッセージIDはi64 |
| [io_guard](persistence/core/io_guard.rs) | [persistence/core/io_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/io_guard.py) | 1.0.6 | 一部対応 | メモリロック中のSQLite接続・保存を検出。呼出箇所はRustのファイルと行で識別、上流の例外一覧なし |
| [maintenance](persistence/housekeeping/maintenance.rs) | [persistence/housekeeping/maintenance.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/housekeeping/maintenance.py) | 1.0.6 | 一部対応 | 整理対象・インポート・エクスポートと変更検出。保存先への適用は未接続 |
| [profile_identity](persistence/housekeeping/profile_identity.rs) | [persistence/housekeeping/profile_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/housekeeping/profile_identity.py) | 1.0.6 | 一部対応 | プロファイル名の変換と競合の表現。DB上の一括変更は未接続 |
| [state_meta](persistence/housekeeping/state_meta.rs) | [persistence/housekeeping/state_meta.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/housekeeping/state_meta.py) | 1.0.6 | 対応 | メタデータのキー検査と6種類の読書き契約 |
| [保存用キー](persistence/core/keys.rs) | [`persistence/core/keys.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/core/keys.py) | 1.0.6 | 対応 | 保存用キーからプロファイル名を抽出。空の名前空間は無効 |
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
| [セッション保存](persistence/sqlite/conversation/sessions.rs) | [`persistence/sqlite/conversation/sessions.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/sessions.py) | 1.0.6 | 一部対応 | 専用SQLite形式でセッションごとに版を管理し、接続と保存時にメモリロックの保持を検査。上流DBの直接利用は対象外 |
| [セッション保持](session_retention.rs) | [`session_retention.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/session_retention.py) | 1.0.6 | 一部対応 | 単独の完了済みセッションを日数で選択。手動・自動を区別して復元。系譜単位の処理と削除は未対応 |
| [整理対象の選択](persistence/sqlite/housekeeping/maintenance.rs) | [`persistence/sqlite/housekeeping/maintenance.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/maintenance.py) | 1.0.6 | 一部対応 | 固定済み・未完了・更新日時不明を除外。ID順に取得 |
| [保守情報](persistence/sqlite/housekeeping/state_meta.rs) | [`persistence/sqlite/housekeeping/state_meta.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/state_meta.py) | 1.0.6 | 対応 | 初回登録順の保持、複数キー取得、条件付き更新、接頭辞検索。受付境界の記録にはsession_admissions表が必要 |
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
| [agent/checkpoints/candidates](agent/checkpoints/candidates.rs) | [agent/checkpoints/candidates.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/candidates.py) | 1.0.6 | 一部対応 | 候補ファイル数の集計とキャッシュ。Unix以外のキャッシュ判定は更新日時のみ |
| [agent/checkpoints/file_versions](agent/checkpoints/file_versions.rs) | [agent/checkpoints/file_versions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/file_versions.py) | 1.0.6 | 一部対応 | ファイルの版の列挙と復元。復元前の保存には呼出側の処理が必要 |
| [agent/checkpoints/maintenance](agent/checkpoints/maintenance.rs) | [agent/checkpoints/maintenance.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/maintenance.py) | 1.0.6 | 一部対応 | 保存済みプロジェクトの保守。定期実行との接続は未対応 |
| [agent/checkpoints/manager](agent/checkpoints/manager.rs) | [agent/checkpoints/manager.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/manager.py) | 1.0.6 | 一部対応 | 作業ルート判定、保存先の除外、履歴一覧と差分件数。スナップショット取得は未接続 |
| [agent/checkpoints/manager_profile_rename](agent/checkpoints/manager_profile_rename.rs) | [agent/checkpoints/manager_profile_rename.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/manager_profile_rename.py) | 1.0.6 | 一部対応 | プロファイル移動時の対象判定と台帳パス変換。Git参照とファイルへの反映は呼出側で実施 |
| [agent/checkpoints/pruning](agent/checkpoints/pruning.rs) | [agent/checkpoints/pruning.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/pruning.py) | 1.0.6 | 一部対応 | 履歴保持数とサイズ上限による整理、ストアの排他。Python版との同時書込みは対象外 |
| [agent/checkpoints/refs](agent/checkpoints/refs.rs) | [agent/checkpoints/refs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/refs.py) | 1.0.6 | 一部対応 | 一覧の番号・ハッシュの解決。番号はASCII数字に限定 |
| [agent/checkpoints/undo_hint](agent/checkpoints/undo_hint.rs) | [agent/checkpoints/undo_hint.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/checkpoints/undo_hint.py) | 1.0.6 | 一部対応 | 直近の操作を戻す案内。日本語・英語対応。タイムゾーン省略時はUTC |
| [agent/completion_notices/awaiting](agent/completion_notices/awaiting.rs) | [agent/completion_notices/awaiting.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/completion_notices/awaiting.py) | 1.0.6 | 一部対応 | 通知の待機と解除。実行ループへの接続は未対応 |
| [agent/completion_notices/offload](agent/completion_notices/offload.rs) | [agent/completion_notices/offload.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/completion_notices/offload.py) | 1.0.6 | 一部対応 | 通知処理の別スレッド実行。実行ループへの接続は未対応 |
| [agent/completion_notices/rendering](agent/completion_notices/rendering.rs) | [agent/completion_notices/rendering.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/completion_notices/rendering.py) | 1.0.6 | 一部対応 | プロセス完了通知の文面生成。一部の表示処理は呼出側から提供 |

履歴の整合性判定と並べ直しはRustライブラリから利用できます。`order_tool_results_by_call(&mut messages)` は履歴をその場で更新し、修復したグループ数を返します。モデルに渡す履歴は必要な場合だけ並べ直します。SQLiteの記録順は変えず、再開可否は保存時の履歴で判定します。欠落した結果の補完やツールの再実行は行いません。[テスト例](tests/session_rules.rs)で対象範囲を確認できます。

### 会話履歴の圧縮

Rust API の `Agent::turn_with_compaction` と `Session::turn_with_compaction` で、モデルへの送信前に履歴の長さを確認できます。呼出側が `CompactionSession` と要約エンジンを `Compression` に渡して有効にします。通常の `turn` は追加の推論を行いません。

`SummaryEngine` を使う場合は、要約を行う `SummaryBackend` と機密情報の除去処理を用意します。データ利用条件が付いた履歴は、必要な条件がすべて `allowed_data_use` に指定された場合だけ要約できます。別モデルで再試行するには `fallback_model` の明示設定が必要です。

SQLiteを使う `Session` では、完了したターンを `compress_context` で手動圧縮できます。圧縮前の履歴は同じDB内に保存されます。圧縮で古い履歴が削除されることはありません。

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

### メッセージ連携の対応表

| Rust | 上流 | 元バージョン | 対応 | 仕様と差異 |
|---|---|---|---|---|
| [hermes_cli/commands](hermes_cli/commands.rs) | [hermes_cli/commands.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_cli/commands.py) | 1.0.6 | 一部対応 | Gatewayで表示するコマンド定義。各コマンドの処理は別途必要 |
| [hermes_cli/commands_platforms](hermes_cli/commands_platforms.rs) | [hermes_cli/commands_platforms.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_cli/commands_platforms.py) | 1.0.6 | 一部対応 | Slackのコマンド名変換、件数制限とマニフェスト生成。他のプラットフォームは未対応 |
| [hermes_cli/slack_cli](hermes_cli/slack_cli.rs) | [hermes_cli/slack_cli.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_cli/slack_cli.py) | 1.0.6 | 一部対応 | Slackアプリの設定情報の生成と書き出し。インストールは含まない |
| [hermes_cli/subcommands/slack](hermes_cli/subcommands/slack.rs) | [hermes_cli/subcommands/slack.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_cli/subcommands/slack.py) | 1.0.6 | 一部対応 | Slack用CLI引数の解析と出力。対話式の登録は未対応 |
| [plugins/platforms/slack/__init__](plugins/platforms/slack/__init__.rs) | [plugins/platforms/slack/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/__init__.py) | 1.0.6 | 一部対応 | アダプターの登録情報。自動接続は行わない |
| [plugins/platforms/slack/adapter_hint](plugins/platforms/slack/adapter_hint.rs) | [plugins/platforms/slack/adapter_hint.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_hint.py) | 1.0.6 | 一部対応 | Slackの利用案内とスレッド案内 |
| [plugins/platforms/slack/adapter_reactions_context](plugins/platforms/slack/adapter_reactions_context.rs) | [plugins/platforms/slack/adapter_reactions_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_reactions_context.py) | 1.0.6 | 一部対応 | リアクションの会話情報への反映 |
| [plugins/platforms/slack/adapter_socket_lifecycle](plugins/platforms/slack/adapter_socket_lifecycle.rs) | [plugins/platforms/slack/adapter_socket_lifecycle.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_socket_lifecycle.py) | 1.0.6 | 一部対応 | Socket Modeの接続状態と再接続判定。通信は呼出側が提供 |
| [plugins/platforms/slack/adapter_vault_code](plugins/platforms/slack/adapter_vault_code.rs) | [plugins/platforms/slack/adapter_vault_code.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/adapter_vault_code.py) | 1.0.6 | 一部対応 | 認証コードの受け渡し。保管先は呼出側が提供 |
| [plugins/platforms/slack/block_kit](plugins/platforms/slack/block_kit.rs) | [plugins/platforms/slack/block_kit.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/block_kit.py) | 1.0.6 | 一部対応 | Block Kitの送信用メッセージ構成 |
| [plugins/platforms/slack/dashboard_card](plugins/platforms/slack/dashboard_card.rs) | [plugins/platforms/slack/dashboard_card.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/slack/dashboard_card.py) | 1.0.6 | 一部対応 | ステータスカードの表示と操作 |
| [gateway/session_a2a](gateway/session_a2a.rs) | [gateway/session_a2a.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_a2a.py) | 1.0.6 | 一部対応 | 転送元と権限の照合、会話識別と完了判定。保存先は呼出側から提供 |
| [plugins/platforms/a2a/__init__](plugins/platforms/a2a/__init__.rs) | [plugins/platforms/a2a/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/a2a/__init__.py) | 1.0.6 | 一部対応 | プロフィールごとの有効化と登録情報。対話設定は未対応 |
| [plugins/platforms/a2a/adapter](plugins/platforms/a2a/adapter.rs) | [plugins/platforms/a2a/adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/a2a/adapter.py) | 1.0.6 | 一部対応 | JSON-RPCタスク送信、状態取得、取消と一覧。常時接続とプッシュ通知は未対応 |
| [plugins/platforms/a2a/card_signature](plugins/platforms/a2a/card_signature.rs) | [plugins/platforms/a2a/card_signature.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/a2a/card_signature.py) | 1.0.6 | 一部対応 | 署名対象の正規化と信頼鍵選択。署名検証はホストが提供 |
| [plugins/platforms/a2a/protocol](plugins/platforms/a2a/protocol.rs) | [plugins/platforms/a2a/protocol.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/a2a/protocol.py) | 1.0.6 | 一部対応 | カード、メッセージ、タスク保管、SSEと制限値、発話の保存。タスクの永続化は未対応 |
| [plugins/platforms/a2a/security](plugins/platforms/a2a/security.rs) | [plugins/platforms/a2a/security.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/a2a/security.py) | 1.0.6 | 一部対応 | 認証と許可判定、ブラウザー由来の要求と入力の検査。資格情報照合はホスト側 |
| [plugins/platforms/a2a/tools](plugins/platforms/a2a/tools.rs) | [plugins/platforms/a2a/tools.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/a2a/tools.py) | 1.0.6 | 一部対応 | 構成済みの相手の照会、呼出と並列実行。通信はホスト側で提供 |
| [plugins/platforms/google_chat/__init__](plugins/platforms/google_chat/__init__.rs) | [plugins/platforms/google_chat/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/google_chat/__init__.py) | 1.0.6 | 一部対応 | アダプター登録の公開。自動検出は未対応 |
| [plugins/platforms/google_chat/adapter](plugins/platforms/google_chat/adapter.rs) | [plugins/platforms/google_chat/adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/google_chat/adapter.py) | 1.0.6 | 一部対応 | HTTPとPub/Sub受信、スレッド・添付・送信。接続監視は未対応 |
| [plugins/platforms/google_chat/cards](plugins/platforms/google_chat/cards.rs) | [plugins/platforms/google_chat/cards.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/google_chat/cards.py) | 1.0.6 | 一部対応 | Cards v2の構成と操作。表示の一部は未対応 |
| [plugins/platforms/google_chat/oauth](plugins/platforms/google_chat/oauth.rs) | [plugins/platforms/google_chat/oauth.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/google_chat/oauth.py) | 1.0.6 | 一部対応 | 利用者別OAuth。クライアントはホスト側で提供 |
| [plugins/platforms/google_chat/setup_files](plugins/platforms/google_chat/setup_files.rs) | [plugins/platforms/google_chat/setup_files.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/google_chat/setup_files.py) | 1.0.6 | 一部対応 | ファイル利用設定。対話型セットアップは一部未対応 |
| [plugins/platforms/line/__init__](plugins/platforms/line/__init__.rs) | [plugins/platforms/line/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/line/__init__.py) | 1.0.6 | 一部対応 | LINEのアダプター登録。自動検出は未対応 |
| [plugins/platforms/line/adapter](plugins/platforms/line/adapter.rs) | [plugins/platforms/line/adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/line/adapter.py) | 1.0.6 | 一部対応 | 署名検査、重複除外、返信・プッシュ・添付・操作ボタン。HTTPと署名検証はホスト側 |
| [plugins/platforms/teams/__init__](plugins/platforms/teams/__init__.rs) | [plugins/platforms/teams/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/teams/__init__.py) | 1.0.6 | 一部対応 | アダプター登録の公開。自動検出は未対応 |
| [plugins/platforms/teams/adapter](plugins/platforms/teams/adapter.rs) | [plugins/platforms/teams/adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/teams/adapter.py) | 1.0.6 | 一部対応 | 認証済みの発話、添付、メンション、承認カードと返信。認証・通信はホスト側 |
| [plugins/platforms/teams/summary_writer](plugins/platforms/teams/summary_writer.rs) | [plugins/platforms/teams/summary_writer.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/platforms/teams/summary_writer.py) | 1.0.6 | 一部対応 | 会議要約のWebhook・Graph配信。通信先の接続はホスト側 |

### 未対応・保留・対象外

以下も同じ参照版を基準にしています。

| 機能 | 対応状況 | 方針 |
|---|---|---|
| 推論プロバイダーへの直接接続 | 未対応 | 利用者が明示した接続先を扱う予定 |
| 上流DBからの移行 | 未対応 | 既存の上流DBを自動変換しない |
| 定期実行 | 一部対応 | Rust APIで実行履歴、引き継ぎ、取消要求と配信待ちを管理。常駐運転と外部送信は未対応 |
| 音声、ブラウザ、シェル、端末UI | 未対応 | 機能ごとに段階的に移植 |
| スキル、その他のプラグイン、デスクトップアプリ | 保留 | 個別のライセンス、依存先、必要な権限を確認 |
| Nousの認証・課金・契約・Portal連携 | 対象外 | 認証情報やOAuthクライアントIDを引き継がず、Nousのサービスには接続しない |
| 上流の自動更新、テレメトリ、プラグインカタログ | 対象外 | 自動送信や上流からの自動インストールを行わない |

## Amateras Agent独自の変更点

- **標準入出力でモデルを差し替え** — [標準入出力アダプター](native/stdio.rs)は、会話履歴 `messages` とツール定義 `tools` をJSON Linesで出力します。呼び出し側は、各要求に対してアシスタントメッセージまたはChat Completions形式の応答を1行ずつ返します。ツール引数はJSON文字列で渡します。
- **実行量の制限** — CLIでは1ターンあたり最大12回のモデル要求、1応答あたり最大32件のツール呼び出し、入力1行あたり最大1 MiBに制限します。標準入力が途中で閉じた場合はエラーで終了します。

## ライセンス

Amateras Agentは[MITライセンス](LICENSE)で提供します。[移植元の著作権・許諾表示](notices/Hermes-Agent.txt)と[依存パッケージの表示](notices/)を同梱しています。SQLite本体はシステムライブラリを使用します。
