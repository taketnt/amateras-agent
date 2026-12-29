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

`claude auth status` で `loggedIn=true` と `authMethod=claude.ai` を確認します。契約種別や残量を保証するものではありません。`--provider claude-subscription-directsdk-experimental --session ID` を指定すると、指定したセッション内の過去のテキストも公式CLIに送ります。過去のユーザー発話ごとに、生成ターン数が0であることを示す応答を待ちます。確認できなければ以降の履歴と今回の質問を送りません。ツールを含む履歴、画像、データ利用条件が指定されたメッセージには対応していません。Amaterasは公式CLIと標準入出力で連携し、HTTP通信や認証ヘッダーを中継しません。CLI内部の追加生成や再送により、1回の呼び出しで複数回の通信が発生する場合があります。共有サーバーでの代理利用、認証情報の受け渡し、別プロバイダーへの自動切替は扱いません。公式CLI本体は同梱しません。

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
| [Gateway HTTP](gateway/platforms/api_server.rs) | [`gateway/platforms/api_server.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server.py) | 1.0.6 | 一部対応 | ローカルHTTP、Chat Completions・Responsesの単一テキスト入力、単一のBearerキー、承認回答、承認要求と終了イベントのSSE |
| [Gateway再送判定](gateway/platforms/api_server_run_idempotency.rs) | [`gateway/platforms/api_server_run_idempotency.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_run_idempotency.py) | 1.0.6 | 一部対応 | SQLiteで実行前に予約。単一プロセス・自動削除なし |
| [gateway/platforms/api_server_authority_runs](gateway/platforms/api_server_authority_runs.rs) | [gateway/platforms/api_server_authority_runs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_authority_runs.py) | 1.0.6 | 一部対応 | 実行権限の照合 |
| [gateway/platforms/api_server_bot_chat](gateway/platforms/api_server_bot_chat.rs) | [gateway/platforms/api_server_bot_chat.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_bot_chat.py) | 1.0.6 | 一部対応 | ボットのチャット入力 |
| [gateway/platforms/api_server_config_guard](gateway/platforms/api_server_config_guard.rs) | [gateway/platforms/api_server_config_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_config_guard.py) | 1.0.6 | 一部対応 | 設定値の検査 |
| [gateway/platforms/api_server_cron_jobs](gateway/platforms/api_server_cron_jobs.rs) | [gateway/platforms/api_server_cron_jobs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_cron_jobs.py) | 1.0.6 | 一部対応 | 定期ジョブの更新 |
| [gateway/platforms/api_server_drain](gateway/platforms/api_server_drain.rs) | [gateway/platforms/api_server_drain.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_drain.py) | 1.0.6 | 一部対応 | 終了前の受付制御 |
| [gateway/platforms/api_server_fire_startup](gateway/platforms/api_server_fire_startup.rs) | [gateway/platforms/api_server_fire_startup.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_fire_startup.py) | 1.0.6 | 一部対応 | 起動時の明示実行条件 |
| [gateway/platforms/api_server_media_parts](gateway/platforms/api_server_media_parts.rs) | [gateway/platforms/api_server_media_parts.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_media_parts.py) | 1.0.6 | 一部対応 | メディア入力の判別 |
| [gateway/platforms/api_server_memory_sessions](gateway/platforms/api_server_memory_sessions.rs) | [gateway/platforms/api_server_memory_sessions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_memory_sessions.py) | 1.0.6 | 一部対応 | セッションのメモリ操作 |
| [gateway/platforms/api_server_openai_routes](gateway/platforms/api_server_openai_routes.rs) | [gateway/platforms/api_server_openai_routes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_openai_routes.py) | 1.0.6 | 一部対応 | Chat・Responsesの入力変換 |
| [gateway/platforms/api_server_profile_prefix](gateway/platforms/api_server_profile_prefix.rs) | [gateway/platforms/api_server_profile_prefix.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_profile_prefix.py) | 1.0.6 | 一部対応 | プロファイルの接頭辞 |
| [gateway/platforms/api_server_request_options](gateway/platforms/api_server_request_options.rs) | [gateway/platforms/api_server_request_options.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_request_options.py) | 1.0.6 | 一部対応 | リクエスト設定の解釈 |
| [gateway/platforms/api_server_response_admissions](gateway/platforms/api_server_response_admissions.rs) | [gateway/platforms/api_server_response_admissions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_response_admissions.py) | 1.0.6 | 一部対応 | 応答の受付管理 |
| [gateway/platforms/api_server_response_identity](gateway/platforms/api_server_response_identity.rs) | [gateway/platforms/api_server_response_identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_response_identity.py) | 1.0.6 | 一部対応 | 応答の識別子 |
| [gateway/platforms/api_server_response_store](gateway/platforms/api_server_response_store.rs) | [gateway/platforms/api_server_response_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_response_store.py) | 1.0.6 | 一部対応 | 応答のSQLite保存 |
| [gateway/platforms/api_server_room_dispatch](gateway/platforms/api_server_room_dispatch.rs) | [gateway/platforms/api_server_room_dispatch.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_room_dispatch.py) | 1.0.6 | 一部対応 | ルームへの振り分け |
| [gateway/platforms/api_server_room_grants](gateway/platforms/api_server_room_grants.rs) | [gateway/platforms/api_server_room_grants.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_room_grants.py) | 1.0.6 | 一部対応 | ルーム権限の検査 |
| [gateway/platforms/api_server_room_link](gateway/platforms/api_server_room_link.rs) | [gateway/platforms/api_server_room_link.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_room_link.py) | 1.0.6 | 一部対応 | ルームのリンク |
| [gateway/platforms/api_server_run_busy](gateway/platforms/api_server_run_busy.rs) | [gateway/platforms/api_server_run_busy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_run_busy.py) | 1.0.6 | 一部対応 | 実行中の競合処理 |
| [gateway/platforms/api_server_store](gateway/platforms/api_server_store.rs) | [gateway/platforms/api_server_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_store.py) | 1.0.6 | 一部対応 | 保存先の管理 |
| [gateway/platforms/api_server_turn_boundary](gateway/platforms/api_server_turn_boundary.rs) | [gateway/platforms/api_server_turn_boundary.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_turn_boundary.py) | 1.0.6 | 一部対応 | ターンの境界判定 |
| [gateway/action_handoff](gateway/action_handoff.rs) | [gateway/action_handoff.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/action_handoff.py) | 1.0.6 | 一部対応 | 再起動元と後継プロセスの照合 |
| [gateway/bot_loop_guard](gateway/bot_loop_guard.rs) | [gateway/bot_loop_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/bot_loop_guard.py) | 1.0.6 | 一部対応 | ボット間の連続応答の抑制 |
| [gateway/bot_peer_notices](gateway/bot_peer_notices.rs) | [gateway/bot_peer_notices.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/bot_peer_notices.py) | 1.0.6 | 一部対応 | 自動通知の可否 |
| [gateway/chat_mute](gateway/chat_mute.rs) | [gateway/chat_mute.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/chat_mute.py) | 1.0.6 | 一部対応 | チャット単位のミュートと受信時刻による判定 |
| [gateway/cwd_placeholder](gateway/cwd_placeholder.rs) | [gateway/cwd_placeholder.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/cwd_placeholder.py) | 1.0.6 | 一部対応 | 実行環境別の作業ディレクトリ解決 |
| [gateway/handoff_target](gateway/handoff_target.rs) | [gateway/handoff_target.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/handoff_target.py) | 1.0.6 | 一部対応 | 引継ぎ先の有効性とホームチャンネルの検査 |
| [gateway/hosted_room_attachments](gateway/hosted_room_attachments.rs) | [gateway/hosted_room_attachments.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_attachments.py) | 1.0.6 | 一部対応 | 添付ファイルの取り扱い |
| [gateway/hosted_room_context](gateway/hosted_room_context.rs) | [gateway/hosted_room_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_context.py) | 1.0.6 | 一部対応 | ルームの文脈 |
| [gateway/hosted_room_discussion](gateway/hosted_room_discussion.rs) | [gateway/hosted_room_discussion.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_discussion.py) | 1.0.6 | 一部対応 | ディスカッションの進行 |
| [gateway/hosted_room_driver](gateway/hosted_room_driver.rs) | [gateway/hosted_room_driver.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_driver.py) | 1.0.6 | 一部対応 | ドライバーの実行制御 |
| [gateway/hosted_room_execution_policy](gateway/hosted_room_execution_policy.rs) | [gateway/hosted_room_execution_policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_execution_policy.py) | 1.0.6 | 一部対応 | 実行ポリシーの検査 |
| [gateway/hosted_room_lead](gateway/hosted_room_lead.rs) | [gateway/hosted_room_lead.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_lead.py) | 1.0.6 | 一部対応 | 進行役の判定 |
| [gateway/hosted_room_links](gateway/hosted_room_links.rs) | [gateway/hosted_room_links.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_links.py) | 1.0.6 | 一部対応 | 接続先と付与権限の保存 |
| [gateway/hosted_room_peer](gateway/hosted_room_peer.rs) | [gateway/hosted_room_peer.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_peer.py) | 1.0.6 | 一部対応 | 接続相手の情報 |
| [gateway/hosted_room_policy_checkpoint](gateway/hosted_room_policy_checkpoint.rs) | [gateway/hosted_room_policy_checkpoint.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_policy_checkpoint.py) | 1.0.6 | 一部対応 | ポリシーの復元 |
| [gateway/hosted_room_replicas](gateway/hosted_room_replicas.rs) | [gateway/hosted_room_replicas.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_replicas.py) | 1.0.6 | 一部対応 | 複製の連番検査、保存、昇格と降格 |
| [gateway/hosted_room_router](gateway/hosted_room_router.rs) | [gateway/hosted_room_router.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_router.py) | 1.0.6 | 一部対応 | ルーム内の配送判定 |
| [gateway/hosted_room_task_input](gateway/hosted_room_task_input.rs) | [gateway/hosted_room_task_input.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_room_task_input.py) | 1.0.6 | 一部対応 | タスク入力の検査 |
| [gateway/hosted_rooms](gateway/hosted_rooms.rs) | [gateway/hosted_rooms.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_rooms.py) | 1.0.6 | 一部対応 | ルームの操作 |
| [gateway/hosted_rooms_common](gateway/hosted_rooms_common.rs) | [gateway/hosted_rooms_common.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_rooms_common.py) | 1.0.6 | 一部対応 | 共通の検査とJSON形式 |
| [gateway/hosted_rooms_gateway_import](gateway/hosted_rooms_gateway_import.rs) | [gateway/hosted_rooms_gateway_import.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/hosted_rooms_gateway_import.py) | 1.0.6 | 一部対応 | 既存ルームの取り込み |
| [gateway/inbound_reply_context](gateway/inbound_reply_context.rs) | [gateway/inbound_reply_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/inbound_reply_context.py) | 1.0.6 | 一部対応 | 返信先と配信記録の照合 |
| [gateway/message_timestamps](gateway/message_timestamps.rs) | [gateway/message_timestamps.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/message_timestamps.py) | 1.0.6 | 一部対応 | 時刻プレフィックスの正規化 |
| [gateway/agent_cache_pressure](gateway/agent_cache_pressure.rs) | [gateway/agent_cache_pressure.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/agent_cache_pressure.py) | 1.0.6 | 一部対応 | メモリ上限と永続化済み履歴の退避候補 |
| [gateway/cron_fire](gateway/cron_fire.rs) | [gateway/cron_fire.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/cron_fire.py) | 1.0.6 | 一部対応 | 定期ジョブの実行予約 |
| [gateway/cron_store_notices](gateway/cron_store_notices.rs) | [gateway/cron_store_notices.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/cron_store_notices.py) | 1.0.6 | 一部対応 | ジョブ保存状態の通知 |
| [gateway/disk_status](gateway/disk_status.rs) | [gateway/disk_status.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/disk_status.py) | 1.0.6 | 一部対応 | ディスク空き容量の判定 |
| [gateway/platform_activation](gateway/platform_activation.rs) | [gateway/platform_activation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platform_activation.py) | 1.0.6 | 一部対応 | 有効化条件の確認 |
| [gateway/platform_adapter](gateway/platform_adapter.rs) | [gateway/platform_adapter.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platform_adapter.py) | 1.0.6 | 一部対応 | プラットフォームの共通インターフェース |
| [gateway/platform_env](gateway/platform_env.rs) | [gateway/platform_env.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platform_env.py) | 1.0.6 | 一部対応 | 設定と環境変数の検査 |
| [gateway/platform_registry](gateway/platform_registry.rs) | [gateway/platform_registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platform_registry.py) | 1.0.6 | 一部対応 | 採用5種と内部APIの登録 |
| [gateway/platforms/_http_client_limits](gateway/platforms/_http_client_limits.rs) | [gateway/platforms/_http_client_limits.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/_http_client_limits.py) | 1.0.6 | 一部対応 | HTTPクライアントの上限 |
| [gateway/platforms/base_chunking](gateway/platforms/base_chunking.rs) | [gateway/platforms/base_chunking.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/base_chunking.py) | 1.0.6 | 一部対応 | Markdownのメッセージ分割 |
| [gateway/platforms/base_delivery_ledger](gateway/platforms/base_delivery_ledger.rs) | [gateway/platforms/base_delivery_ledger.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/base_delivery_ledger.py) | 1.0.6 | 一部対応 | 配信記録と復旧判定 |
| [gateway/platforms/base_exec_approval](gateway/platforms/base_exec_approval.rs) | [gateway/platforms/base_exec_approval.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/base_exec_approval.py) | 1.0.6 | 一部対応 | 操作内容を明示する承認カード |
| [gateway/platforms/base_image_sniff](gateway/platforms/base_image_sniff.rs) | [gateway/platforms/base_image_sniff.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/base_image_sniff.py) | 1.0.6 | 一部対応 | 画像形式の判定 |
| [gateway/platforms/base_log_safety](gateway/platforms/base_log_safety.rs) | [gateway/platforms/base_log_safety.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/base_log_safety.py) | 1.0.6 | 一部対応 | ログのURLとパスの秘匿化 |
| [gateway/platforms/base_media_flags](gateway/platforms/base_media_flags.rs) | [gateway/platforms/base_media_flags.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/base_media_flags.py) | 1.0.6 | 一部対応 | 添付ファイルごとの表示フラグ |
| [gateway/platforms/base_post_delivery](gateway/platforms/base_post_delivery.rs) | [gateway/platforms/base_post_delivery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/base_post_delivery.py) | 1.0.6 | 一部対応 | 配信後の一回限りの処理 |
| [gateway/restart_loop_guard](gateway/restart_loop_guard.rs) | [gateway/restart_loop_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/restart_loop_guard.py) | 1.0.6 | 一部対応 | 再起動の連続発生を抑止 |
| [gateway/restart_notice](gateway/restart_notice.rs) | [gateway/restart_notice.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/restart_notice.py) | 1.0.6 | 一部対応 | 再起動時の通知 |
| [gateway/run_shutdown_home_notice](gateway/run_shutdown_home_notice.rs) | [gateway/run_shutdown_home_notice.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/run_shutdown_home_notice.py) | 1.0.6 | 一部対応 | 終了時のホーム通知 |
| [gateway/session_active_list](gateway/session_active_list.rs) | [gateway/session_active_list.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_active_list.py) | 1.0.6 | 一部対応 | 権限確認済みの実行セッション一覧 |
| [gateway/session_api](gateway/session_api.rs) | [gateway/session_api.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_api.py) | 1.0.6 | 一部対応 | APIセッションの作成と再開 |
| [gateway/session_api_media](gateway/session_api_media.rs) | [gateway/session_api_media.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_api_media.py) | 1.0.6 | 一部対応 | 画像の保存と復元 |
| [gateway/session_api_turn](gateway/session_api_turn.rs) | [gateway/session_api_turn.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_api_turn.py) | 1.0.6 | 一部対応 | APIターンの受付 |
| [gateway/session_approval_mode](gateway/session_approval_mode.rs) | [gateway/session_approval_mode.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_approval_mode.py) | 1.0.6 | 一部対応 | 承認モードの表示 |
| [gateway/session_bot](gateway/session_bot.rs) | [gateway/session_bot.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_bot.py) | 1.0.6 | 一部対応 | Botの受信処理 |
| [gateway/session_bot_cancel](gateway/session_bot_cancel.rs) | [gateway/session_bot_cancel.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_bot_cancel.py) | 1.0.6 | 一部対応 | Bot実行の取消 |
| [gateway/session_bot_mailbox](gateway/session_bot_mailbox.rs) | [gateway/session_bot_mailbox.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_bot_mailbox.py) | 1.0.6 | 一部対応 | 受領記録をプロファイル別にSQLiteへ保存 |
| [gateway/session_bot_outcome](gateway/session_bot_outcome.rs) | [gateway/session_bot_outcome.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_bot_outcome.py) | 1.0.6 | 一部対応 | Bot実行の結果 |
| [gateway/session_bot_state](gateway/session_bot_state.rs) | [gateway/session_bot_state.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_bot_state.py) | 1.0.6 | 一部対応 | Botの状態判定 |
| [gateway/session_claim_return](gateway/session_claim_return.rs) | [gateway/session_claim_return.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_claim_return.py) | 1.0.6 | 一部対応 | 実行権の返却と競合判定 |
| [gateway/session_clarify_batch](gateway/session_clarify_batch.rs) | [gateway/session_clarify_batch.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_clarify_batch.py) | 1.0.6 | 一部対応 | 複数質問の一括受付 |
| [gateway/session_clarify_lock](gateway/session_clarify_lock.rs) | [gateway/session_clarify_lock.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_clarify_lock.py) | 1.0.6 | 一部対応 | 個別回答の確定 |
| [gateway/session_cold_review](gateway/session_cold_review.rs) | [gateway/session_cold_review.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_cold_review.py) | 1.0.6 | 一部対応 | 履歴のページ取得 |
| [gateway/session_complete_path](gateway/session_complete_path.rs) | [gateway/session_complete_path.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_complete_path.py) | 1.0.6 | 一部対応 | セッションの作業パスでの補完 |
| [gateway/session_completion_notes](gateway/session_completion_notes.rs) | [gateway/session_completion_notes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_completion_notes.py) | 1.0.6 | 一部対応 | 完了通知と親処理の再開条件 |
| [gateway/session_db_recovery](gateway/session_db_recovery.rs) | [gateway/session_db_recovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_db_recovery.py) | 1.0.6 | 一部対応 | DB再接続の待機制御 |
| [gateway/session_deferred_pick](gateway/session_deferred_pick.rs) | [gateway/session_deferred_pick.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_deferred_pick.py) | 1.0.6 | 一部対応 | 保留中のモデル設定と再実行の抑止 |
| [gateway/session_detached](gateway/session_detached.rs) | [gateway/session_detached.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_detached.py) | 1.0.6 | 一部対応 | 切断セッションの処理 |
| [gateway/session_detached_workers](gateway/session_detached_workers.rs) | [gateway/session_detached_workers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_detached_workers.py) | 1.0.6 | 一部対応 | 切断時のワーカー状態 |
| [gateway/session_server_requests](gateway/session_server_requests.rs) | [gateway/session_server_requests.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_server_requests.py) | 1.0.6 | 一部対応 | 質問の再表示・回答権限と終了処理 |
| [agent/context_references](agent/context_references.rs) | [agent/context_references.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/context_references.py) | 1.0.6 | 一部対応 | 参照構文の解釈とパスの表示 |
| [agent/reply_quote](agent/reply_quote.rs) | [agent/reply_quote.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/reply_quote.py) | 1.0.6 | 一部対応 | 返信引用の検査とモデル入力の整形 |
| [gateway/session_automation](gateway/session_automation.rs) | [gateway/session_automation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_automation.py) | 1.0.6 | 一部対応 | 完了受付の照会と通知の表示 |
| [gateway/session_busy_controls](gateway/session_busy_controls.rs) | [gateway/session_busy_controls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_busy_controls.py) | 1.0.6 | 一部対応 | 実行中の操作権限 |
| [gateway/session_command_sink](gateway/session_command_sink.rs) | [gateway/session_command_sink.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_command_sink.py) | 1.0.6 | 一部対応 | コマンド処理の応答と次の入力の保持 |
| [gateway/session_connections](gateway/session_connections.rs) | [gateway/session_connections.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_connections.py) | 1.0.6 | 一部対応 | 接続状態の照会と応答 |
| [gateway/session_context](gateway/session_context.rs) | [gateway/session_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_context.py) | 1.0.6 | 一部対応 | セッションの環境設定 |
| [gateway/session_context_refs](gateway/session_context_refs.rs) | [gateway/session_context_refs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_context_refs.py) | 1.0.6 | 一部対応 | 参照展開の範囲と拒否判定 |
| [gateway/session_contract](gateway/session_contract.rs) | [gateway/session_contract.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_contract.py) | 1.0.6 | 一部対応 | セッションと権限の共通型 |
| [gateway/session_control_actions](gateway/session_control_actions.rs) | [gateway/session_control_actions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_control_actions.py) | 1.0.6 | 一部対応 | 操作要求の振り分け |
| [gateway/session_controls](gateway/session_controls.rs) | [gateway/session_controls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_controls.py) | 1.0.6 | 一部対応 | 購読と制御メソッドの検証 |
| [gateway/session_display](gateway/session_display.rs) | [gateway/session_display.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_display.py) | 1.0.6 | 一部対応 | 送信単位の表示情報と添付参照 |
| [gateway/session_envelope](gateway/session_envelope.rs) | [gateway/session_envelope.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_envelope.py) | 1.0.6 | 一部対応 | 配信情報の正規化 |
| [gateway/session_events](gateway/session_events.rs) | [gateway/session_events.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_events.py) | 1.0.6 | 一部対応 | イベントの保持と再取得 |
| [gateway/session_file_versions](gateway/session_file_versions.rs) | [gateway/session_file_versions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_file_versions.py) | 1.0.6 | 一部対応 | 単一ファイルの履歴と復元 |
| [gateway/session_group_controls](gateway/session_group_controls.rs) | [gateway/session_group_controls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_group_controls.py) | 1.0.6 | 一部対応 | グループの検査・操作 |
| [gateway/session_hello](gateway/session_hello.rs) | [gateway/session_hello.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hello.py) | 1.0.6 | 一部対応 | 接続時の認証と再開の受付 |
| [gateway/session_history_mount](gateway/session_history_mount.rs) | [gateway/session_history_mount.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_history_mount.py) | 1.0.6 | 一部対応 | プロファイル単位の履歴参照 |
| [gateway/session_info_reads](gateway/session_info_reads.rs) | [gateway/session_info_reads.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_info_reads.py) | 1.0.6 | 一部対応 | セッション情報の取得 |
| [gateway/session_info_route](gateway/session_info_route.rs) | [gateway/session_info_route.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_info_route.py) | 1.0.6 | 一部対応 | 情報照会の経路選択 |
| [gateway/session_pending_controls](gateway/session_pending_controls.rs) | [gateway/session_pending_controls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_pending_controls.py) | 1.0.6 | 一部対応 | 保留中の承認と回答 |
| [gateway/session_queued_controls](gateway/session_queued_controls.rs) | [gateway/session_queued_controls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_queued_controls.py) | 1.0.6 | 一部対応 | 待機キューの制御 |
| [plugins/__init__](plugins/__init__.rs) | [plugins/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/__init__.py) | 1.0.6 | 一部対応 | 有効なプロバイダーの明示登録 |
| [plugins/model-providers/anthropic/__init__](plugins/model-providers/anthropic/__init__.rs) | [plugins/model-providers/anthropic/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/model-providers/anthropic/__init__.py) | 1.0.6 | 一部対応 | Anthropicの設定とモデル一覧 |
| [plugins/model-providers/azure-foundry/__init__](plugins/model-providers/azure-foundry/__init__.rs) | [plugins/model-providers/azure-foundry/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/model-providers/azure-foundry/__init__.py) | 1.0.6 | 一部対応 | Azure Foundryの設定 |
| [plugins/model-providers/bedrock/__init__](plugins/model-providers/bedrock/__init__.rs) | [plugins/model-providers/bedrock/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/model-providers/bedrock/__init__.py) | 1.0.6 | 一部対応 | Bedrockの設定 |
| [plugins/model-providers/custom/__init__](plugins/model-providers/custom/__init__.rs) | [plugins/model-providers/custom/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/model-providers/custom/__init__.py) | 1.0.6 | 一部対応 | カスタム接続先の設定 |
| [plugins/model-providers/openai-codex/__init__](plugins/model-providers/openai-codex/__init__.rs) | [plugins/model-providers/openai-codex/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/model-providers/openai-codex/__init__.py) | 1.0.6 | 一部対応 | Codex用プロファイル |
| [plugins/model-providers/openrouter/__init__](plugins/model-providers/openrouter/__init__.rs) | [plugins/model-providers/openrouter/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/model-providers/openrouter/__init__.py) | 1.0.6 | 一部対応 | OpenRouterの経路設定 |
| [plugins/model-providers/vertex/__init__](plugins/model-providers/vertex/__init__.rs) | [plugins/model-providers/vertex/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/model-providers/vertex/__init__.py) | 1.0.6 | 一部対応 | Vertexの設定 |
| [plugins/plugin_loader](plugins/plugin_loader.rs) | [plugins/plugin_loader.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/plugin_loader.py) | 1.0.6 | 一部対応 | 静的な選択条件とディレクトリ検査 |
| [plugins/plugin_storage](plugins/plugin_storage.rs) | [plugins/plugin_storage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/plugin_storage.py) | 1.0.6 | 一部対応 | プラグイン単位のデータ領域とSQLite |
| [plugins/plugin_utils](plugins/plugin_utils.rs) | [plugins/plugin_utils.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/plugin_utils.py) | 1.0.6 | 一部対応 | 並行初期化の重複防止 |
| [plugins/web/_common](plugins/web/_common.rs) | [plugins/web/_common.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/web/_common.py) | 1.0.6 | 一部対応 | 取得量の上限と結果整形 |
| [plugins/web/exa/__init__](plugins/web/exa/__init__.rs) | [plugins/web/exa/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/web/exa/__init__.py) | 1.0.6 | 一部対応 | Exaの明示登録 |
| [plugins/web/exa/provider](plugins/web/exa/provider.rs) | [plugins/web/exa/provider.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/web/exa/provider.py) | 1.0.6 | 一部対応 | 抜粋付き検索とページ本文の取得、通信はホスト提供 |
| [providers/__init__](providers/__init__.rs) | [providers/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/providers/__init__.py) | 1.0.6 | 一部対応 | プロファイルの登録と検索 |
| [providers/base](providers/base.rs) | [providers/base.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/providers/base.py) | 1.0.6 | 一部対応 | プロバイダー定義の検査 |
| [providers/model](providers/model.rs) | [providers/model.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/providers/model.py) | 1.0.6 | 一部対応 | モデルの解決 |
| [providers/plugin_reload](providers/plugin_reload.rs) | [providers/plugin_reload.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/providers/plugin_reload.py) | 1.0.6 | 一部対応 | プロファイルの再読込 |
| [tools/web_result_cache](tools/web_result_cache.rs) | [tools/web_result_cache.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/web_result_cache.py) | 1.0.6 | 一部対応 | プロファイルごとの検索キャッシュと同一要求の集約 |
| [tools/web_tools](tools/web_tools.rs) | [tools/web_tools.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/web_tools.py) | 1.0.6 | 一部対応 | 許可済みのExa検索と取得 |
| [tools/web_tools_extract](tools/web_tools_extract.rs) | [tools/web_tools_extract.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/web_tools_extract.py) | 1.0.6 | 一部対応 | 取得前後のURL照合と重複排除 |
| [tools/web_tools_truncate](tools/web_tools_truncate.rs) | [tools/web_tools_truncate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/web_tools_truncate.py) | 1.0.6 | 一部対応 | 画像データの置換と文字数制限 |
| [tools/website_policy](tools/website_policy.rs) | [tools/website_policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/website_policy.py) | 1.0.6 | 一部対応 | ドメインの拒否規則 |
| [hermes_state_loop_guard](hermes_state_loop_guard.rs) | [hermes_state_loop_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/hermes_state_loop_guard.py) | 1.0.6 | 一部対応 | イベントループ上の同期DB呼び出しの検出 |
| [plugins/context_engine/__init__](plugins/context_engine/__init__.rs) | [plugins/context_engine/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/context_engine/__init__.py) | 1.0.6 | 一部対応 | コンテキスト処理の選択 |
| [plugins/cron_providers/__init__](plugins/cron_providers/__init__.rs) | [plugins/cron_providers/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/cron_providers/__init__.py) | 1.0.6 | 一部対応 | スケジューラーの登録 |
| [plugins/delegation/default/__init__](plugins/delegation/default/__init__.rs) | [plugins/delegation/default/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/delegation/default/__init__.py) | 1.0.6 | 一部対応 | 委譲処理の登録 |
| [plugins/disk-cleanup/__init__](plugins/disk-cleanup/__init__.rs) | [plugins/disk-cleanup/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/disk-cleanup/__init__.py) | 1.0.6 | 一部対応 | 容量整理の登録 |
| [plugins/disk-cleanup/disk_cleanup](plugins/disk-cleanup/disk_cleanup.rs) | [plugins/disk-cleanup/disk_cleanup.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/disk-cleanup/disk_cleanup.py) | 1.0.6 | 一部対応 | 整理候補の判定 |
| [plugins/kanban/dashboard/plugin_api](plugins/kanban/dashboard/plugin_api.rs) | [plugins/kanban/dashboard/plugin_api.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/kanban/dashboard/plugin_api.py) | 1.0.6 | 一部対応 | ボードのAPI操作 |
| [plugins/memory/__init__](plugins/memory/__init__.rs) | [plugins/memory/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/memory/__init__.py) | 1.0.6 | 一部対応 | メモリ提供元の選択 |
| [plugins/memory/config_schema](plugins/memory/config_schema.rs) | [plugins/memory/config_schema.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/memory/config_schema.py) | 1.0.6 | 一部対応 | 秘密値を返さない設定定義 |
| [plugins/memory/query_rewrite](plugins/memory/query_rewrite.rs) | [plugins/memory/query_rewrite.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/memory/query_rewrite.py) | 1.0.6 | 一部対応 | 受領済み応答から検索語を抽出 |
| [plugins/secret_store/__init__](plugins/secret_store/__init__.rs) | [plugins/secret_store/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/secret_store/__init__.py) | 1.0.6 | 一部対応 | 秘密情報ストアの選択 |
| [storage_errors](storage_errors.rs) | [storage_errors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/storage_errors.py) | 1.0.6 | 一部対応 | SQLiteエラーと全文検索の破損判別 |
| [storage_limits](storage_limits.rs) | [storage_limits.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/storage_limits.py) | 1.0.6 | 一部対応 | 会話の再開と出力の件数上限 |
| [storage_space](storage_space.rs) | [storage_space.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/storage_space.py) | 1.0.6 | 一部対応 | 空き容量の検査と予備領域の管理 |
| [bots/delivery_status](bots/delivery_status.rs) | [bots/delivery_status.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/delivery_status.py) | 1.0.6 | 一部対応 | 配信状態 |
| [bots/dm_chain](bots/dm_chain.rs) | [bots/dm_chain.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/dm_chain.py) | 1.0.6 | 一部対応 | DM連鎖 |
| [bots/dm_coordination](bots/dm_coordination.rs) | [bots/dm_coordination.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/dm_coordination.py) | 1.0.6 | 一部対応 | DM調整 |
| [bots/dm_delivery](bots/dm_delivery.rs) | [bots/dm_delivery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/dm_delivery.py) | 1.0.6 | 一部対応 | DM配信 |
| [bots/dm_outcome](bots/dm_outcome.rs) | [bots/dm_outcome.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/dm_outcome.py) | 1.0.6 | 一部対応 | DM結果 |
| [bots/failure_reasons](bots/failure_reasons.rs) | [bots/failure_reasons.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/failure_reasons.py) | 1.0.6 | 一部対応 | 失敗理由 |
| [bots/live_delivery](bots/live_delivery.rs) | [bots/live_delivery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/live_delivery.py) | 1.0.6 | 一部対応 | ライブ配信 |
| [bots/relay](bots/relay.rs) | [bots/relay.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/relay.py) | 1.0.6 | 一部対応 | 中継キューと重複排除 |
| [bots/roster_probe](bots/roster_probe.rs) | [bots/roster_probe.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/bots/roster_probe.py) | 1.0.6 | 一部対応 | 稼働ボットの照会 |
| [gateway/session_finite](gateway/session_finite.rs) | [gateway/session_finite.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_finite.py) | 1.0.6 | 一部対応 | 単発実行・無人実行の受付とプロセス保持 |
| [gateway/session_handoff](gateway/session_handoff.rs) | [gateway/session_handoff.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_handoff.py) | 1.0.6 | 一部対応 | 移管先の解決・予約と状態照会 |
| [gateway/session_images](gateway/session_images.rs) | [gateway/session_images.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_images.py) | 1.0.6 | 一部対応 | 画像保存とダイジェスト検証 |
| [gateway/session_inbox](gateway/session_inbox.rs) | [gateway/session_inbox.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_inbox.py) | 1.0.6 | 一部対応 | 定期実行の受信箱・既読管理 |
| [gateway/session_ingress](gateway/session_ingress.rs) | [gateway/session_ingress.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_ingress.py) | 1.0.6 | 一部対応 | 入力の受付と実行 |
| [gateway/session_ingress_burst](gateway/session_ingress_burst.rs) | [gateway/session_ingress_burst.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_ingress_burst.py) | 1.0.6 | 一部対応 | 連続入力の順序・期限管理 |
| [gateway/session_ingress_context](gateway/session_ingress_context.rs) | [gateway/session_ingress_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_ingress_context.py) | 1.0.6 | 一部対応 | 接続照合と再認可 |
| [gateway/session_ingress_live_turn](gateway/session_ingress_live_turn.rs) | [gateway/session_ingress_live_turn.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_ingress_live_turn.py) | 1.0.6 | 一部対応 | 進行中の回答経路と重複排除 |
| [gateway/session_ingress_media](gateway/session_ingress_media.rs) | [gateway/session_ingress_media.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_ingress_media.py) | 1.0.6 | 一部対応 | 添付入力の照合 |
| [gateway/session_input_cancel](gateway/session_input_cancel.rs) | [gateway/session_input_cancel.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_input_cancel.py) | 1.0.6 | 一部対応 | 入力取消と世代別割込 |
| [gateway/session_listing](gateway/session_listing.rs) | [gateway/session_listing.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_listing.py) | 1.0.6 | 一部対応 | 保存セッションの絞り込みとページング |
| [gateway/session_live_listing](gateway/session_live_listing.rs) | [gateway/session_live_listing.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_live_listing.py) | 1.0.6 | 一部対応 | 稼働中セッションの権限別表示 |
| [gateway/session_local](gateway/session_local.rs) | [gateway/session_local.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_local.py) | 1.0.6 | 一部対応 | ローカル作成予約 |
| [gateway/session_local_adoption](gateway/session_local_adoption.rs) | [gateway/session_local_adoption.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_local_adoption.py) | 1.0.6 | 一部対応 | 圧縮履歴の引継ぎ |
| [gateway/session_local_close](gateway/session_local_close.rs) | [gateway/session_local_close.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_local_close.py) | 1.0.6 | 一部対応 | 終了確認 |
| [gateway/session_local_editor](gateway/session_local_editor.rs) | [gateway/session_local_editor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_local_editor.py) | 1.0.6 | 一部対応 | ACP編集ごとの承認 |
| [gateway/session_local_inventory](gateway/session_local_inventory.rs) | [gateway/session_local_inventory.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_local_inventory.py) | 1.0.6 | 一部対応 | ツール集計とキャッシュ |
| [gateway/session_local_mcp](gateway/session_local_mcp.rs) | [gateway/session_local_mcp.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_local_mcp.py) | 1.0.6 | 一部対応 | MCP接続情報と永続化用指紋の分離 |
| [gateway/session_local_migration](gateway/session_local_migration.rs) | [gateway/session_local_migration.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_local_migration.py) | 1.0.6 | 一部対応 | 旧設定からの移行予約 |
| [tools/bot_delivery_status](tools/bot_delivery_status.rs) | [tools/bot_delivery_status.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_delivery_status.py) | 1.0.6 | 一部対応 | 配信状態のツール窓口 |
| [tools/bot_failure_reasons](tools/bot_failure_reasons.rs) | [tools/bot_failure_reasons.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_failure_reasons.py) | 1.0.6 | 一部対応 | 失敗理由のツール窓口 |
| [tools/bot_live_delivery](tools/bot_live_delivery.rs) | [tools/bot_live_delivery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_live_delivery.py) | 1.0.6 | 一部対応 | ライブ配信のツール窓口 |
| [tools/bot_mode_dm](tools/bot_mode_dm.rs) | [tools/bot_mode_dm.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_mode_dm.py) | 1.0.6 | 一部対応 | DM配信のツール窓口 |
| [tools/bot_mode_dm_chain](tools/bot_mode_dm_chain.rs) | [tools/bot_mode_dm_chain.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_mode_dm_chain.py) | 1.0.6 | 一部対応 | DM連鎖のツール窓口 |
| [tools/bot_mode_dm_coordination](tools/bot_mode_dm_coordination.rs) | [tools/bot_mode_dm_coordination.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_mode_dm_coordination.py) | 1.0.6 | 一部対応 | DM調整のツール窓口 |
| [tools/bot_mode_dm_outcome](tools/bot_mode_dm_outcome.rs) | [tools/bot_mode_dm_outcome.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_mode_dm_outcome.py) | 1.0.6 | 一部対応 | DM結果のツール窓口 |
| [tools/bot_mode_probe](tools/bot_mode_probe.rs) | [tools/bot_mode_probe.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_mode_probe.py) | 1.0.6 | 一部対応 | 稼働ボットの照会のツール窓口 |
| [tools/bot_relay](tools/bot_relay.rs) | [tools/bot_relay.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/bot_relay.py) | 1.0.6 | 一部対応 | 中継キューと重複排除のツール窓口 |
| [gateway/session_discovery](gateway/session_discovery.rs) | [gateway/session_discovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_discovery.py) | 1.0.6 | 一部対応 | 権限別コマンド補完とプラグイン一覧 |
| [gateway/session_hosted_attachments](gateway/session_hosted_attachments.rs) | [gateway/session_hosted_attachments.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hosted_attachments.py) | 1.0.6 | 一部対応 | ルーム添付の受付 |
| [gateway/session_hosted_controls](gateway/session_hosted_controls.rs) | [gateway/session_hosted_controls.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hosted_controls.py) | 1.0.6 | 一部対応 | ルーム操作の認可 |
| [gateway/session_hosted_member_homes](gateway/session_hosted_member_homes.rs) | [gateway/session_hosted_member_homes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hosted_member_homes.py) | 1.0.6 | 一部対応 | 参加者ホームの解決 |
| [gateway/session_hosted_members](gateway/session_hosted_members.rs) | [gateway/session_hosted_members.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hosted_members.py) | 1.0.6 | 一部対応 | 参加者の照合 |
| [gateway/session_hosted_rpc](gateway/session_hosted_rpc.rs) | [gateway/session_hosted_rpc.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hosted_rpc.py) | 1.0.6 | 一部対応 | ルームRPC |
| [gateway/session_hosted_service](gateway/session_hosted_service.rs) | [gateway/session_hosted_service.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hosted_service.py) | 1.0.6 | 一部対応 | ルームの操作と永続化 |
| [gateway/session_hosted_transport](gateway/session_hosted_transport.rs) | [gateway/session_hosted_transport.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_hosted_transport.py) | 1.0.6 | 一部対応 | 添付分割とダイジェスト |
| [gateway/session_operator](gateway/session_operator.rs) | [gateway/session_operator.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_operator.py) | 1.0.6 | 一部対応 | ローカル操作の主体照合 |
| [gateway/session_picker_fields](gateway/session_picker_fields.rs) | [gateway/session_picker_fields.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_picker_fields.py) | 1.0.6 | 一部対応 | ワークスペース別一覧と現在区間 |
| [gateway/session_private_reply](gateway/session_private_reply.rs) | [gateway/session_private_reply.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_private_reply.py) | 1.0.6 | 一部対応 | 個別返信経路の維持 |
| [gateway/session_producer_lifecycle](gateway/session_producer_lifecycle.rs) | [gateway/session_producer_lifecycle.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_producer_lifecycle.py) | 1.0.6 | 一部対応 | 入力元の終了処理 |
| [gateway/session_prompt_history](gateway/session_prompt_history.rs) | [gateway/session_prompt_history.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_prompt_history.py) | 1.0.6 | 一部対応 | 所有者限定の入力履歴 |
| [gateway/session_prompt_hooks](gateway/session_prompt_hooks.rs) | [gateway/session_prompt_hooks.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_prompt_hooks.py) | 1.0.6 | 一部対応 | 質問開始・完了通知の機密除去と順序制御 |
| [gateway/session_prompt_ledger](gateway/session_prompt_ledger.rs) | [gateway/session_prompt_ledger.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_prompt_ledger.py) | 1.0.6 | 一部対応 | 質問と回答状態の永続化・失効 |
| [gateway/session_prompt_pin](gateway/session_prompt_pin.rs) | [gateway/session_prompt_pin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_prompt_pin.py) | 1.0.6 | 一部対応 | 固定プロンプトの検証と保存 |
| [gateway/session_prompt_restore](gateway/session_prompt_restore.rs) | [gateway/session_prompt_restore.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_prompt_restore.py) | 1.0.6 | 一部対応 | 未回答の質問復旧と再受付 |
| [gateway/session_prompt_suggestion](gateway/session_prompt_suggestion.rs) | [gateway/session_prompt_suggestion.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_prompt_suggestion.py) | 1.0.6 | 一部対応 | 確定ターン別の提案配信判定 |
| [gateway/session_queue_batch](gateway/session_queue_batch.rs) | [gateway/session_queue_batch.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_queue_batch.py) | 1.0.6 | 一部対応 | 入力の一括受付 |
| [gateway/session_queue_hold](gateway/session_queue_hold.rs) | [gateway/session_queue_hold.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_queue_hold.py) | 1.0.6 | 一部対応 | キュー保留の制御 |
| [gateway/session_readiness](gateway/session_readiness.rs) | [gateway/session_readiness.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_readiness.py) | 1.0.6 | 一部対応 | プロファイル別の利用可否照会 |
| [gateway/session_results](gateway/session_results.rs) | [gateway/session_results.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_results.py) | 1.0.6 | 一部対応 | 実行結果の世代別確定 |
| [gateway/session_retry_admission](gateway/session_retry_admission.rs) | [gateway/session_retry_admission.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_retry_admission.py) | 1.0.6 | 一部対応 | 再試行時の履歴更新 |
| [gateway/session_settlement_recovery](gateway/session_settlement_recovery.rs) | [gateway/session_settlement_recovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_settlement_recovery.py) | 1.0.6 | 一部対応 | 実行結果の復旧 |
| [gateway/session_stored_reads](gateway/session_stored_reads.rs) | [gateway/session_stored_reads.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_stored_reads.py) | 1.0.6 | 一部対応 | 保存済みセッションの参照 |
| [gateway/session_transcript](gateway/session_transcript.rs) | [gateway/session_transcript.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_transcript.py) | 1.0.6 | 一部対応 | 会話履歴の取得 |
| [gateway/session_transcript_rows](gateway/session_transcript_rows.rs) | [gateway/session_transcript_rows.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_transcript_rows.py) | 1.0.6 | 一部対応 | 履歴行の変換と重複排除 |
| [gateway/session_transcript_subagent](gateway/session_transcript_subagent.rs) | [gateway/session_transcript_subagent.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_transcript_subagent.py) | 1.0.6 | 一部対応 | 子セッションの親子関係の照合 |
| [gateway/session_unattended_unknown](gateway/session_unattended_unknown.rs) | [gateway/session_unattended_unknown.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_unattended_unknown.py) | 1.0.6 | 一部対応 | 無人実行の結果不明時の処理 |
| [gateway/session_usage](gateway/session_usage.rs) | [gateway/session_usage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/session_usage.py) | 1.0.6 | 一部対応 | セッション使用量の集計 |
| [Gateway Runs](gateway/platforms/api_server_runs.rs) | [`gateway/platforms/api_server_runs.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/gateway/platforms/api_server_runs.py) | 1.0.6 | 一部対応 | テキスト入力、HTTP 202の応答形式、終了状態の判定。実行ID照会と再起動後の重複排除に対応 |
| [外部CLI経由の推論](claude-subscription-directsdk/directsdk.rs) | [directsdk.py](https://github.com/NousResearch/hermes-official-plugins/blob/1b6b4148f3c6d11617caa9bca7b5ad634cba7df6/claude-subscription-directsdk/directsdk.py) · [MIT](notices/Claude-Subscription-DirectSDK.txt) | 0.5.12 | 一部対応 | 明示選択・テキスト履歴の再送と応答確認。HTTP中継は対象外。ツール連携・画像は未対応 |
| [エージェントの状態](run_agent.rs) | [`run_agent.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/run_agent.py) | 1.0.6 | 一部対応 | 通常はメモリ内で保持。セッションIDを指定すると履歴とタスクを保存 |
| [会話ループ](agent/conversation_loop.rs) | [`agent/conversation_loop.py`](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/agent/conversation_loop.py) | 1.0.6 | 一部対応 | ツールを順番に実行し、結果を次の要求に含める。並列実行・再試行・履歴圧縮は未対応 |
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
| [allowlist_file](approval/allowlist_file.rs) | [approval/allowlist_file.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/allowlist_file.py) | 1.0.6 | 一部対応 | 許可ファイルの読み取りと更新 |
| [boundary](approval/boundary.rs) | [approval/boundary.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/boundary.py) | 1.0.6 | 一部対応 | 承認の境界と有効範囲 |
| [clarify_batch](approval/clarify_batch.rs) | [approval/clarify_batch.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/clarify_batch.py) | 1.0.6 | 一部対応 | 確認事項の一括管理 |
| [clarify_gateway](approval/clarify_gateway.rs) | [approval/clarify_gateway.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/clarify_gateway.py) | 1.0.6 | 一部対応 | Gateway経由の確認と応答者の照合 |
| [context](approval/context.rs) | [approval/context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/context.py) | 1.0.6 | 一部対応 | セッションと操作単位の承認判定 |
| [expired_rules](approval/expired_rules.rs) | [approval/expired_rules.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/expired_rules.py) | 1.0.6 | 一部対応 | 期限切れ規則の更新提案 |
| [floors](approval/floors.rs) | [approval/floors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/floors.py) | 1.0.6 | 一部対応 | コマンドの許可前検査 |
| [human_input_hooks](approval/human_input_hooks.rs) | [approval/human_input_hooks.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/human_input_hooks.py) | 1.0.6 | 一部対応 | 人の入力に連動する処理 |
| [human_wait](approval/human_wait.rs) | [approval/human_wait.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/human_wait.py) | 1.0.6 | 一部対応 | 回答待ちと期限管理 |
| [notify_lease](approval/notify_lease.rs) | [approval/notify_lease.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/notify_lease.py) | 1.0.6 | 一部対応 | 承認通知の重複抑止 |
| [preapproved](approval/preapproved.rs) | [approval/preapproved.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/preapproved.py) | 1.0.6 | 一部対応 | 事前承認限定の処理と保留記録 |
| [prompt](approval/prompt.rs) | [approval/prompt.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/prompt.py) | 1.0.6 | 一部対応 | 承認選択肢と応答の受け渡し |
| [provenance](approval/provenance.rs) | [approval/provenance.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/provenance.py) | 1.0.6 | 一部対応 | 承認の由来の確認 |
| [schedule_card](approval/schedule_card.rs) | [approval/schedule_card.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/schedule_card.py) | 1.0.6 | 一部対応 | スケジュール確認カード |
| [slash_confirm](approval/slash_confirm.rs) | [approval/slash_confirm.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/slash_confirm.py) | 1.0.6 | 一部対応 | スラッシュコマンドの確認 |
| [smart](approval/smart.rs) | [approval/smart.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/smart.py) | 1.0.6 | 一部対応 | 明示的に渡された審査結果の解析。自動推論なし |
| [threat_patterns](approval/threat_patterns.rs) | [approval/threat_patterns.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/threat_patterns.py) | 1.0.6 | 一部対応 | 不可視文字と一部の指示改ざん検査 |
| [write_approval](approval/write_approval.rs) | [approval/write_approval.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/write_approval.py) | 1.0.6 | 一部対応 | 書き込み要求の保留と照合 |
| [yolo](approval/yolo.rs) | [approval/yolo.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/yolo.py) | 1.0.6 | 一部対応 | セッションフラグの復元。ツール権限は変更しない |
| [detection/ansi_c](approval/detection/ansi_c.rs) | [approval/detection/ansi_c.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/ansi_c.py) | 1.0.6 | 一部対応 | ANSI C形式の引用展開 |
| [detection/applescript](approval/detection/applescript.rs) | [approval/detection/applescript.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/applescript.py) | 1.0.6 | 一部対応 | AppleScript実行の審査判定 |
| [detection/config_set](approval/detection/config_set.rs) | [approval/detection/config_set.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/config_set.py) | 1.0.6 | 一部対応 | 承認設定の書換え検知 |
| [detection/deny_projection](approval/detection/deny_projection.rs) | [approval/detection/deny_projection.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/deny_projection.py) | 1.0.6 | 一部対応 | 拒否ルール用の引数正規化 |
| [detection/env_split](approval/detection/env_split.rs) | [approval/detection/env_split.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/env_split.py) | 1.0.6 | 一部対応 | 環境オプションの字句分割 |
| [detection/fetch_exec](approval/detection/fetch_exec.rs) | [approval/detection/fetch_exec.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/fetch_exec.py) | 1.0.6 | 一部対応 | 取得後の実行検知 |
| [detection/git_options](approval/detection/git_options.rs) | [approval/detection/git_options.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/git_options.py) | 1.0.6 | 一部対応 | Gitオプション解析 |
| [detection/grep_spans](approval/detection/grep_spans.rs) | [approval/detection/grep_spans.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/grep_spans.py) | 1.0.6 | 一部対応 | 検索語に含まれる引用範囲 |
| [detection/hermes_store](approval/detection/hermes_store.rs) | [approval/detection/hermes_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/hermes_store.py) | 1.0.6 | 一部対応 | Amaterasのデータ保存先の保護 |
| [detection/home_fold](approval/detection/home_fold.rs) | [approval/detection/home_fold.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/home_fold.py) | 1.0.6 | 一部対応 | ホームパスの正規化 |
| [detection/output_options](approval/detection/output_options.rs) | [approval/detection/output_options.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/output_options.py) | 1.0.6 | 一部対応 | 出力先引数の抽出 |
| [detection/parser_budget](approval/detection/parser_budget.rs) | [approval/detection/parser_budget.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/parser_budget.py) | 1.0.6 | 一部対応 | 構文解析の上限と打切り |
| [detection/patterns](approval/detection/patterns.rs) | [approval/detection/patterns.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/patterns.py) | 1.0.6 | 一部対応 | コマンドのリスク分類と承認への接続 |
| [detection/pipe_launchers](approval/detection/pipe_launchers.rs) | [approval/detection/pipe_launchers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/pipe_launchers.py) | 1.0.6 | 一部対応 | パイプによる起動の検査 |
| [detection/quoted_args](approval/detection/quoted_args.rs) | [approval/detection/quoted_args.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/quoted_args.py) | 1.0.6 | 一部対応 | 引用した引数の検査 |
| [detection/quoted_newlines](approval/detection/quoted_newlines.rs) | [approval/detection/quoted_newlines.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/quoted_newlines.py) | 1.0.6 | 一部対応 | 引用内の改行の処理 |
| [detection/remote_power](approval/detection/remote_power.rs) | [approval/detection/remote_power.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/remote_power.py) | 1.0.6 | 一部対応 | 遠隔の電源操作検知 |
| [detection/remote_vcs](approval/detection/remote_vcs.rs) | [approval/detection/remote_vcs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/remote_vcs.py) | 1.0.6 | 一部対応 | リモートリポジトリ変更の検知 |
| [detection/self_repo_guard](approval/detection/self_repo_guard.rs) | [approval/detection/self_repo_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/self_repo_guard.py) | 1.0.6 | 一部対応 | 実行元のリポジトリ変更検知 |
| [detection/shell_heredoc](approval/detection/shell_heredoc.rs) | [approval/detection/shell_heredoc.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/shell_heredoc.py) | 1.0.6 | 一部対応 | ヒアドキュメントの範囲判定 |
| [detection/shell_tokens](approval/detection/shell_tokens.rs) | [approval/detection/shell_tokens.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/shell_tokens.py) | 1.0.6 | 一部対応 | シェルの字句分割 |
| [detection/sudo_stdin](approval/detection/sudo_stdin.rs) | [approval/detection/sudo_stdin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/sudo_stdin.py) | 1.0.6 | 一部対応 | 標準入力を使う権限操作の検知 |
| [detection/variation_selectors](approval/detection/variation_selectors.rs) | [approval/detection/variation_selectors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/variation_selectors.py) | 1.0.6 | 一部対応 | 不可視の異体字セレクタ検知 |
| [detection/windows_hardline](approval/detection/windows_hardline.rs) | [approval/detection/windows_hardline.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/windows_hardline.py) | 1.0.6 | 一部対応 | Windowsの操作判定 |
| [detection/wmic](approval/detection/wmic.rs) | [approval/detection/wmic.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/wmic.py) | 1.0.6 | 一部対応 | WMIC操作の検査 |
| [detection/wrappers](approval/detection/wrappers.rs) | [approval/detection/wrappers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/detection/wrappers.py) | 1.0.6 | 一部対応 | ラッパー経由のコマンド抽出 |
| [承認と記憶](approval/gate.rs) | [approval/gate.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/approval/gate.py) | 1.0.6 | 一部対応 | 人の承認、同一操作のセッション・永続記憶、取消。承認画面は呼び出し元が提供 |
| [書き込み前検査](plugins/security-guidance/__init__.rs) | [security-guidance/__init__.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/security-guidance/__init__.py) | 1.0.6 | 一部対応 | 警告・拒否をライブラリで提供。ツール連携は未対応 |
| [検出ルール](plugins/security-guidance/patterns.rs) | [security-guidance/patterns.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/plugins/security-guidance/patterns.py) | 1.0.6 | 一部対応（独自実装） | 両版で .env 系のNode.js証明書検証無効化とGitHub Actionsの一括書き込み権限を検出。拡張版はPEM秘密鍵ヘッダーとRustの証明書検証無効化も検出 |
| [mcp/auth/coordinator](tools/mcp/auth/coordinator.rs) | [tools/mcp/auth/coordinator.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/auth/coordinator.py) | 1.0.6 | 一部対応 | 発行者と接続先の照合・明示的な認証開始 |
| [mcp/auth/flows](tools/mcp/auth/flows.rs) | [tools/mcp/auth/flows.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/auth/flows.py) | 1.0.6 | 一部対応 | 認証状態の管理。ブラウザ起動はホスト側 |
| [mcp/auth/storage](tools/mcp/auth/storage.rs) | [tools/mcp/auth/storage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/auth/storage.py) | 1.0.6 | 一部対応 | ローカルの認証先情報と更新の排他。トークンの中継なし |
| [mcp/call_failures](tools/mcp/call_failures.rs) | [tools/mcp/call_failures.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/call_failures.py) | 1.0.6 | 一部対応 | 送信段階別のエラー判定 |
| [mcp/connection](tools/mcp/connection.rs) | [tools/mcp/connection.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/connection.py) | 1.0.6 | 一部対応 | 接続世代と切断処理 |
| [mcp/elicitation](tools/mcp/elicitation.rs) | [tools/mcp/elicitation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/elicitation.py) | 1.0.6 | 一部対応 | 入力要求の検証と取消 |
| [mcp/errors](tools/mcp/errors.rs) | [tools/mcp/errors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/errors.py) | 1.0.6 | 一部対応 | 接続先の検証・エラー分類 |
| [mcp/events](tools/mcp/events.rs) | [tools/mcp/events.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/events.py) | 1.0.6 | 一部対応 | イベント購読と解除。常駐更新なし |
| [mcp/handlers](tools/mcp/handlers.rs) | [tools/mcp/handlers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/handlers.py) | 1.0.6 | 一部対応 | 操作単位の認可と結果処理 |
| [mcp/lost_reply](tools/mcp/lost_reply.rs) | [tools/mcp/lost_reply.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/lost_reply.py) | 1.0.6 | 一部対応 | 応答が失われた操作の扱い |
| [mcp/manager](tools/mcp/manager.rs) | [tools/mcp/manager.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/manager.py) | 1.0.6 | 一部対応 | 明示的な接続・ツール取得・呼び出し |
| [mcp/models](tools/mcp/models.rs) | [tools/mcp/models.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/models.py) | 1.0.6 | 一部対応 | サーバー設定とフィルター |
| [mcp/policy](tools/mcp/policy.rs) | [tools/mcp/policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/policy.py) | 1.0.6 | 一部対応 | サーバー・操作・引数に基づく許可、確認、拒否 |
| [mcp/runtime](tools/mcp/runtime.rs) | [tools/mcp/runtime.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/runtime.py) | 1.0.6 | 一部対応 | 接続状態と再接続待ち |
| [mcp/schema](tools/mcp/schema.rs) | [tools/mcp/schema.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/schema.py) | 1.0.6 | 一部対応 | ツール定義の変換と検査 |
| [mcp/structured_output](tools/mcp/structured_output.rs) | [tools/mcp/structured_output.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/structured_output.py) | 1.0.6 | 一部対応 | 構造化された結果の抽出 |
| [mcp/transport](tools/mcp/transport.rs) | [tools/mcp/transport.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp/transport.py) | 1.0.6 | 一部対応 | ホスト提供の通信境界。自動接続なし |
| [terminal_backends/process_registry](terminal_backends/process_registry.rs) | [terminal_backends/process_registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry.py) | 1.0.6 | 一部対応 | プロセスの復元・世代と入出力の管理 |
| [tools/ansi_strip](tools/ansi_strip.rs) | [tools/ansi_strip.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/ansi_strip.py) | 1.0.6 | 一部対応 | ANSI制御文字の処理 |
| [tools/approval](tools/approval.rs) | [tools/approval.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/approval.py) | 1.0.6 | 一部対応 | 承認APIへの転送 |
| [tools/approval_context](tools/approval_context.rs) | [tools/approval_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/approval_context.py) | 1.0.6 | 一部対応 | 承認コンテキストへの転送 |
| [tools/approval_notify_lease](tools/approval_notify_lease.rs) | [tools/approval_notify_lease.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/approval_notify_lease.py) | 1.0.6 | 一部対応 | 通知期限管理への転送 |
| [tools/approval_wrappers](tools/approval_wrappers.rs) | [tools/approval_wrappers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/approval_wrappers.py) | 1.0.6 | 一部対応 | 起動コマンド解析への転送 |
| [tools/approval_yolo](tools/approval_yolo.rs) | [tools/approval_yolo.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/approval_yolo.py) | 1.0.6 | 一部対応 | セッションフラグ管理への転送 |
| [tools/arg_coercion](tools/arg_coercion.rs) | [tools/arg_coercion.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/arg_coercion.py) | 1.0.6 | 一部対応 | スキーマに沿った型変換 |
| [tools/arg_validation](tools/arg_validation.rs) | [tools/arg_validation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/arg_validation.py) | 1.0.6 | 一部対応 | 必須引数と未知引数の検査 |
| [tools/mcp_elicitation_form](tools/mcp_elicitation_form.rs) | [tools/mcp_elicitation_form.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp_elicitation_form.py) | 1.0.6 | 一部対応 | MCP入力フォームへの転送 |
| [tools/mcp_oauth](tools/mcp_oauth.rs) | [tools/mcp_oauth.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp_oauth.py) | 1.0.6 | 一部対応 | 認証フローへの転送 |
| [tools/mcp_tool_discovery](tools/mcp_tool_discovery.rs) | [tools/mcp_tool_discovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/mcp_tool_discovery.py) | 1.0.6 | 一部対応 | MCPツール取得への転送 |
| [tools/process_registry](tools/process_registry.rs) | [tools/process_registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/process_registry.py) | 1.0.6 | 一部対応 | プロセス管理への転送 |
| [tools/process_registry_access](tools/process_registry_access.rs) | [tools/process_registry_access.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/process_registry_access.py) | 1.0.6 | 一部対応 | 操作主体とタスク所有者の照合 |
| [tools/process_registry_awaiting](tools/process_registry_awaiting.rs) | [tools/process_registry_awaiting.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/process_registry_awaiting.py) | 1.0.6 | 一部対応 | 完了通知と保留管理 |
| [tools/process_registry_handoff](tools/process_registry_handoff.rs) | [tools/process_registry_handoff.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/process_registry_handoff.py) | 1.0.6 | 一部対応 | 実行の引き継ぎ条件 |
| [tools/process_registry_stdin](tools/process_registry_stdin.rs) | [tools/process_registry_stdin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/process_registry_stdin.py) | 1.0.6 | 一部対応 | 入力の形式・上限確認 |
| [tools/process_registry_wait_policy](tools/process_registry_wait_policy.rs) | [tools/process_registry_wait_policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/process_registry_wait_policy.py) | 1.0.6 | 一部対応 | 待機時間と通知方針 |
| [tools/registry](tools/registry.rs) | [tools/registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/registry.py) | 1.0.6 | 一部対応 | ツールの選択・登録と承認後の呼出 |
| [tools/schema_sanitizer](tools/schema_sanitizer.rs) | [tools/schema_sanitizer.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/schema_sanitizer.py) | 1.0.6 | 一部対応 | サービス別の定義調整 |
| [tools/schemas](tools/schemas.rs) | [tools/schemas.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/schemas.py) | 1.0.6 | 一部対応 | 利用可能ツールの定義生成 |
| [tools/toolsets](tools/toolsets.rs) | [tools/toolsets.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/tools/toolsets.py) | 1.0.6 | 一部対応 | ツールセットの選択と構成 |
| [terminal_backends/config](terminal_backends/config.rs) | [terminal_backends/config.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/config.py) | 1.0.6 | 一部対応 | プロファイル別の端末設定 |
| [terminal_backends/environment](terminal_backends/environment.rs) | [terminal_backends/environment.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/environment.py) | 1.0.6 | 一部対応 | 許可と世代を照合した前景実行 |
| [terminal_backends/environment_foreground](terminal_backends/environment_foreground.rs) | [terminal_backends/environment_foreground.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/environment_foreground.py) | 1.0.6 | 一部対応 | 前景処理の重複防止と割り込み |
| [terminal_backends/environment_output](terminal_backends/environment_output.rs) | [terminal_backends/environment_output.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/environment_output.py) | 1.0.6 | 一部対応 | 出力の上限管理 |
| [terminal_backends/environment_processes](terminal_backends/environment_processes.rs) | [terminal_backends/environment_processes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/environment_processes.py) | 1.0.6 | 一部対応 | 子プロセスと実行範囲の照合 |
| [terminal_backends/environment_session_env](terminal_backends/environment_session_env.rs) | [terminal_backends/environment_session_env.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/environment_session_env.py) | 1.0.6 | 一部対応 | セッション別の表示環境 |
| [terminal_backends/environment_wait](terminal_backends/environment_wait.rs) | [terminal_backends/environment_wait.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/environment_wait.py) | 1.0.6 | 一部対応 | 待機期限と割り込み履歴 |
| [terminal_backends/fd_wait](terminal_backends/fd_wait.rs) | [terminal_backends/fd_wait.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/fd_wait.py) | 1.0.6 | 一部対応 | 入出力の待ち時間管理 |
| [terminal_backends/hosted_scope](terminal_backends/hosted_scope.rs) | [terminal_backends/hosted_scope.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/hosted_scope.py) | 1.0.6 | 一部対応 | サンドボックスの所有者と実行範囲 |
| [terminal_backends/local_env_policy](terminal_backends/local_env_policy.rs) | [terminal_backends/local_env_policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/local_env_policy.py) | 1.0.6 | 一部対応 | 許可した環境変数だけを子処理に渡す |
| [terminal_backends/local_pythonpath](terminal_backends/local_pythonpath.rs) | [terminal_backends/local_pythonpath.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/local_pythonpath.py) | 1.0.6 | 一部対応 | Python実行パスの制限 |
| [terminal_backends/path_utils](terminal_backends/path_utils.rs) | [terminal_backends/path_utils.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/path_utils.py) | 1.0.6 | 一部対応 | 作業パスの解決 |
| [terminal_backends/process_registry_checkpoint](terminal_backends/process_registry_checkpoint.rs) | [terminal_backends/process_registry_checkpoint.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_checkpoint.py) | 1.0.6 | 一部対応 | プロセス状態の保存と復元 |
| [terminal_backends/process_registry_env_log](terminal_backends/process_registry_env_log.rs) | [terminal_backends/process_registry_env_log.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_env_log.py) | 1.0.6 | 一部対応 | 実行環境のログ管理 |
| [terminal_backends/process_registry_env_scope](terminal_backends/process_registry_env_scope.rs) | [terminal_backends/process_registry_env_scope.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_env_scope.py) | 1.0.6 | 一部対応 | 環境単位の処理範囲管理 |
| [terminal_backends/process_registry_output_log](terminal_backends/process_registry_output_log.rs) | [terminal_backends/process_registry_output_log.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_output_log.py) | 1.0.6 | 一部対応 | UTF-8出力ログの管理 |
| [terminal_backends/process_registry_ownership](terminal_backends/process_registry_ownership.rs) | [terminal_backends/process_registry_ownership.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_ownership.py) | 1.0.6 | 一部対応 | プロセス所有者と世代の照合 |
| [terminal_backends/process_registry_results](terminal_backends/process_registry_results.rs) | [terminal_backends/process_registry_results.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_results.py) | 1.0.6 | 一部対応 | 終了結果と通知先の照合 |
| [terminal_backends/process_registry_termination](terminal_backends/process_registry_termination.rs) | [terminal_backends/process_registry_termination.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_termination.py) | 1.0.6 | 一部対応 | 終了操作の権限と対象の検査 |
| [terminal_backends/process_registry_wait](terminal_backends/process_registry_wait.rs) | [terminal_backends/process_registry_wait.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_wait.py) | 1.0.6 | 一部対応 | 処理結果の待機期限 |
| [terminal_backends/process_registry_wsl](terminal_backends/process_registry_wsl.rs) | [terminal_backends/process_registry_wsl.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/process_registry_wsl.py) | 1.0.6 | 一部対応 | WSLのプロセス情報の扱い |
| [terminal_backends/streams](terminal_backends/streams.rs) | [terminal_backends/streams.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/streams.py) | 1.0.6 | 一部対応 | 入出力と実行ホストのインターフェース |
| [terminal_backends/teardown_scope](terminal_backends/teardown_scope.rs) | [terminal_backends/teardown_scope.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/teardown_scope.py) | 1.0.6 | 一部対応 | 所有者単位の終了処理 |
| [terminal_backends/terminal_scope](terminal_backends/terminal_scope.rs) | [terminal_backends/terminal_scope.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/terminal_scope.py) | 1.0.6 | 一部対応 | タスク単位の設定と識別情報 |
| [terminal_backends/workspace_paths](terminal_backends/workspace_paths.rs) | [terminal_backends/workspace_paths.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/workspace_paths.py) | 1.0.6 | 一部対応 | 作業ディレクトリの解決 |
| [terminal_backends/backends](terminal_backends/backends.rs) | [terminal_backends/backends.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/backends.py) | 1.0.6 | 一部対応 | 明示登録した実行先の選択 |
| [terminal_backends/conformance](terminal_backends/conformance.rs) | [terminal_backends/conformance.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/conformance.py) | 1.0.6 | 一部対応 | 環境の適合性確認 |
| [terminal_backends/credential_files](terminal_backends/credential_files.rs) | [terminal_backends/credential_files.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/credential_files.py) | 1.0.6 | 一部対応 | 資格情報ファイルのパス判定。マウントなし |
| [terminal_backends/daytona](terminal_backends/daytona.rs) | [terminal_backends/daytona.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/daytona.py) | 1.0.6 | 一部対応 | 既存環境の再利用条件 |
| [terminal_backends/device](terminal_backends/device.rs) | [terminal_backends/device.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/device.py) | 1.0.6 | 一部対応 | 端末の所有者と操作の照合 |
| [terminal_backends/docker](terminal_backends/docker.rs) | [terminal_backends/docker.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/docker.py) | 1.0.6 | 一部対応 | 既存のローカルイメージと実行条件 |
| [terminal_backends/docker_egress](terminal_backends/docker_egress.rs) | [terminal_backends/docker_egress.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/docker_egress.py) | 1.0.6 | 一部対応 | コンテナの外部通信制御 |
| [terminal_backends/docker_mount_guard](terminal_backends/docker_mount_guard.rs) | [terminal_backends/docker_mount_guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/docker_mount_guard.py) | 1.0.6 | 一部対応 | マウント元のパス検査 |
| [terminal_backends/docker_ownership](terminal_backends/docker_ownership.rs) | [terminal_backends/docker_ownership.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/docker_ownership.py) | 1.0.6 | 一部対応 | コンテナ所有者の検証 |
| [terminal_backends/env_passthrough](terminal_backends/env_passthrough.rs) | [terminal_backends/env_passthrough.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/env_passthrough.py) | 1.0.6 | 一部対応 | 許可された環境変数の選別 |
| [terminal_backends/file_sync](terminal_backends/file_sync.rs) | [terminal_backends/file_sync.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/file_sync.py) | 1.0.6 | 一部対応 | 公開可能なファイルの同期判定 |
| [terminal_backends/lifecycle](terminal_backends/lifecycle.rs) | [terminal_backends/lifecycle.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/lifecycle.py) | 1.0.6 | 一部対応 | 実行中環境の保持とアイドル回収 |
| [terminal_backends/local](terminal_backends/local.rs) | [terminal_backends/local.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/local.py) | 1.0.6 | 一部対応 | ローカル実行ホストの承認境界 |
| [terminal_backends/local_secret_handoff](terminal_backends/local_secret_handoff.rs) | [terminal_backends/local_secret_handoff.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/local_secret_handoff.py) | 1.0.6 | 一部対応 | 秘密変数名の世代管理。値の転送なし |
| [terminal_backends/macos_open](terminal_backends/macos_open.rs) | [terminal_backends/macos_open.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/macos_open.py) | 1.0.6 | 一部対応 | macOSで開く操作の計画 |
| [terminal_backends/managed_modal](terminal_backends/managed_modal.rs) | [terminal_backends/managed_modal.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/managed_modal.py) | 1.0.6 | 一部対応 | 期限・応答・中止の判定のみ。Nous接続なし |
| [terminal_backends/modal](terminal_backends/modal.rs) | [terminal_backends/modal.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/modal.py) | 1.0.6 | 一部対応 | 実行環境の設定と寿命管理 |
| [terminal_backends/plugin](terminal_backends/plugin.rs) | [terminal_backends/plugin.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/plugin.py) | 1.0.6 | 一部対応 | プロバイダーの明示登録 |
| [terminal_backends/plugin_secret_env](terminal_backends/plugin_secret_env.rs) | [terminal_backends/plugin_secret_env.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/plugin_secret_env.py) | 1.0.6 | 一部対応 | プラグインの秘密項目名の抽出 |
| [terminal_backends/pty_query_responder](terminal_backends/pty_query_responder.rs) | [terminal_backends/pty_query_responder.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/pty_query_responder.py) | 1.0.6 | 一部対応 | 端末制御シーケンスの応答判定 |
| [terminal_backends/remote_common](terminal_backends/remote_common.rs) | [terminal_backends/remote_common.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/remote_common.py) | 1.0.6 | 一部対応 | リモート実行環境の所有者と期限 |
| [terminal_backends/ssh](terminal_backends/ssh.rs) | [terminal_backends/ssh.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/ssh.py) | 1.0.6 | 一部対応 | SSH接続の共有条件 |
| [terminal_backends/sudo](terminal_backends/sudo.rs) | [terminal_backends/sudo.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/sudo.py) | 1.0.6 | 一部対応 | 権限昇格コマンドの静的識別 |
| [terminal_backends/sudo_askpass](terminal_backends/sudo_askpass.rs) | [terminal_backends/sudo_askpass.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/sudo_askpass.py) | 1.0.6 | 一部対応 | 入力方式の検査。パスワード送信なし |
| [terminal_backends/sudo_password_note](terminal_backends/sudo_password_note.rs) | [terminal_backends/sudo_password_note.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/sudo_password_note.py) | 1.0.6 | 一部対応 | バックエンド単位の通知重複抑止 |
| [terminal_backends/vercel_sandbox](terminal_backends/vercel_sandbox.rs) | [terminal_backends/vercel_sandbox.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/terminal_backends/vercel_sandbox.py) | 1.0.6 | 一部対応 | サンドボックスの資源設定 |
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
| [conversation/_errors](persistence/sqlite/conversation/_errors.rs) | [persistence/sqlite/conversation/_errors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_errors.py) | 1.0.6 | 一部対応 | セッション別の拒否と圧縮終了のエラー変換 |
| [conversation/_store/api_content](persistence/sqlite/conversation/_store/api_content.rs) | [persistence/sqlite/conversation/_store/api_content.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/api_content.py) | 1.0.6 | 一部対応 | 元の利用者行を照合してAPI用本文を更新 |
| [conversation/_store/core](persistence/sqlite/conversation/_store/core.rs) | [persistence/sqlite/conversation/_store/core.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/core.py) | 1.0.6 | 一部対応 | 履歴復旧の上限と内部メッセージの識別 |
| [conversation/_store/detached_results](persistence/sqlite/conversation/_store/detached_results.rs) | [persistence/sqlite/conversation/_store/detached_results.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/detached_results.py) | 1.0.6 | 一部対応 | 切り離された処理の結果を重複排除 |
| [conversation/_store/display_writes](persistence/sqlite/conversation/_store/display_writes.rs) | [persistence/sqlite/conversation/_store/display_writes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/display_writes.py) | 1.0.6 | 一部対応 | メッセージの表示属性を同一トランザクション内で更新 |
| [conversation/_store/gateway](persistence/sqlite/conversation/_store/gateway.rs) | [persistence/sqlite/conversation/_store/gateway.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/gateway.py) | 1.0.6 | 一部対応 | ルーティングキーごとの最新セッションの取得 |
| [conversation/_store/identity](persistence/sqlite/conversation/_store/identity.rs) | [persistence/sqlite/conversation/_store/identity.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/identity.py) | 1.0.6 | 一部対応 | メッセージとツール呼び出し識別子の整理 |
| [conversation/_store/local_lineage](persistence/sqlite/conversation/_store/local_lineage.rs) | [persistence/sqlite/conversation/_store/local_lineage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/local_lineage.py) | 1.0.6 | 一部対応 | リセットと圧縮後の会話の連続性を検査 |
| [conversation/_store/local_migration](persistence/sqlite/conversation/_store/local_migration.rs) | [persistence/sqlite/conversation/_store/local_migration.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/local_migration.py) | 1.0.6 | 一部対応 | 旧セッションの所有者情報を照合 |
| [conversation/_store/media](persistence/sqlite/conversation/_store/media.rs) | [persistence/sqlite/conversation/_store/media.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/media.py) | 1.0.6 | 一部対応 | 削除候補の添付データと退避データを記録 |
| [conversation/_store/messages_sql](persistence/sqlite/conversation/_store/messages_sql.rs) | [persistence/sqlite/conversation/_store/messages_sql.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/messages_sql.py) | 1.0.6 | 一部対応 | 圧縮要約の時刻付与とツール呼び出し数の復元 |
| [conversation/_store/model_config](persistence/sqlite/conversation/_store/model_config.rs) | [persistence/sqlite/conversation/_store/model_config.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/model_config.py) | 1.0.6 | 一部対応 | セッションごとのモデル設定 |
| [conversation/_store/prompt_refresh](persistence/sqlite/conversation/_store/prompt_refresh.rs) | [persistence/sqlite/conversation/_store/prompt_refresh.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/prompt_refresh.py) | 1.0.6 | 一部対応 | プロンプト更新世代の管理 |
| [conversation/_store/prompt_refs](persistence/sqlite/conversation/_store/prompt_refs.rs) | [persistence/sqlite/conversation/_store/prompt_refs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/prompt_refs.py) | 1.0.6 | 一部対応 | 共通プロンプトの参照管理 |
| [conversation/_store/removed_copies](persistence/sqlite/conversation/_store/removed_copies.rs) | [persistence/sqlite/conversation/_store/removed_copies.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/removed_copies.py) | 1.0.6 | 一部対応 | 削除済みの複製を識別子と出現順で照合 |
| [conversation/_store/replayed_user](persistence/sqlite/conversation/_store/replayed_user.rs) | [persistence/sqlite/conversation/_store/replayed_user.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/replayed_user.py) | 1.0.6 | 一部対応 | 再送利用者メッセージの照合 |
| [conversation/_store/reply_delivery](persistence/sqlite/conversation/_store/reply_delivery.rs) | [persistence/sqlite/conversation/_store/reply_delivery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/reply_delivery.py) | 1.0.6 | 一部対応 | 応答保留と配信確定の記録 |
| [conversation/_store/reply_hold_rows](persistence/sqlite/conversation/_store/reply_hold_rows.rs) | [persistence/sqlite/conversation/_store/reply_hold_rows.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/reply_hold_rows.py) | 1.0.6 | 一部対応 | 保留中の行の索引と段階的な既存データ反映 |
| [conversation/_store/rules](persistence/sqlite/conversation/_store/rules.rs) | [persistence/sqlite/conversation/_store/rules.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/rules.py) | 1.0.6 | 一部対応 | 時刻の妥当性とデータ利用条件の復元 |
| [conversation/_store/session_list](persistence/sqlite/conversation/_store/session_list.rs) | [persistence/sqlite/conversation/_store/session_list.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/session_list.py) | 1.0.6 | 一部対応 | 圧縮後の最新セッション情報を一覧に反映 |
| [conversation/_store/sql_common](persistence/sqlite/conversation/_store/sql_common.rs) | [persistence/sqlite/conversation/_store/sql_common.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/sql_common.py) | 1.0.6 | 一部対応 | 既存会話ストアへの列追加と系統照会 |
| [conversation/_store/todo](persistence/sqlite/conversation/_store/todo.rs) | [persistence/sqlite/conversation/_store/todo.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/todo.py) | 1.0.6 | 一部対応 | 過去のタスク更新結果を会話履歴から抽出 |
| [conversation/_store/tool_preview](persistence/sqlite/conversation/_store/tool_preview.rs) | [persistence/sqlite/conversation/_store/tool_preview.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/tool_preview.py) | 1.0.6 | 一部対応 | ツール結果の省略表示。保存内容は維持 |
| [conversation/_store/transcript_paging](persistence/sqlite/conversation/_store/transcript_paging.rs) | [persistence/sqlite/conversation/_store/transcript_paging.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/transcript_paging.py) | 1.0.6 | 一部対応 | 表示・全履歴・有効行のカーソルページング |
| [conversation/_store/turn_clock](persistence/sqlite/conversation/_store/turn_clock.rs) | [persistence/sqlite/conversation/_store/turn_clock.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/turn_clock.py) | 1.0.6 | 一部対応 | ターンの開始時間と稼働状態の記録 |
| [conversation/_store/uid_carry](persistence/sqlite/conversation/_store/uid_carry.rs) | [persistence/sqlite/conversation/_store/uid_carry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/uid_carry.py) | 1.0.6 | 一部対応 | 圧縮時の識別子と時刻の引き継ぎ |
| [conversation/_store/uid_projection](persistence/sqlite/conversation/_store/uid_projection.rs) | [persistence/sqlite/conversation/_store/uid_projection.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/uid_projection.py) | 1.0.6 | 一部対応 | セッション内の重複表示を整理 |
| [conversation/_store/worker_lifecycle](persistence/sqlite/conversation/_store/worker_lifecycle.rs) | [persistence/sqlite/conversation/_store/worker_lifecycle.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/worker_lifecycle.py) | 1.0.6 | 一部対応 | ワーカーのセッション作成と継承 |
| [conversation/_store/write_guards](persistence/sqlite/conversation/_store/write_guards.rs) | [persistence/sqlite/conversation/_store/write_guards.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/write_guards.py) | 1.0.6 | 一部対応 | 圧縮ロックとターン占有を照合 |
| [workers/_context](persistence/sqlite/workers/_context.rs) | [persistence/sqlite/workers/_context.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/_context.py) | 1.0.6 | 一部対応 | ワーカー実行環境の復元 |
| [workers/_executions](persistence/sqlite/workers/_executions.rs) | [persistence/sqlite/workers/_executions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/_executions.py) | 1.0.6 | 一部対応 | 登録・引き継ぎ・所有世代の確認 |
| [workers/_gateway](persistence/sqlite/workers/_gateway.rs) | [persistence/sqlite/workers/_gateway.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/_gateway.py) | 1.0.6 | 一部対応 | ワーカーの予約と配信状態の記録 |
| [workers/_lifecycle](persistence/sqlite/workers/_lifecycle.rs) | [persistence/sqlite/workers/_lifecycle.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/_lifecycle.py) | 1.0.6 | 一部対応 | ワーカーセッションの更新と終了 |
| [workers/_runtime_workers](persistence/sqlite/workers/_runtime_workers.rs) | [persistence/sqlite/workers/_runtime_workers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/_runtime_workers.py) | 1.0.6 | 一部対応 | 子ワーカーと切断時の状態管理 |
| [workers/executions](persistence/sqlite/workers/executions.rs) | [persistence/sqlite/workers/executions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/workers/executions.py) | 1.0.6 | 一部対応 | 操作結果と履歴追記をSQLiteで管理。委譲の全操作は未対応 |
| [conversation/_store/compaction_display](persistence/sqlite/conversation/_store/compaction_display.rs) | [persistence/sqlite/conversation/_store/compaction_display.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/compaction_display.py) | 1.0.6 | 一部対応 | 圧縮後の元本文・応答の表示と再照合 |
| [conversation/_store/coverage](persistence/sqlite/conversation/_store/coverage.rs) | [persistence/sqlite/conversation/_store/coverage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/coverage.py) | 1.0.6 | 一部対応 | 圧縮で残す行と未解決行の判定 |
| [conversation/_store/display_reconcile](persistence/sqlite/conversation/_store/display_reconcile.rs) | [persistence/sqlite/conversation/_store/display_reconcile.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/display_reconcile.py) | 1.0.6 | 一部対応 | 表示識別子と順序の再構築 |
| [conversation/_store/legacy_display](persistence/sqlite/conversation/_store/legacy_display.rs) | [persistence/sqlite/conversation/_store/legacy_display.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/legacy_display.py) | 1.0.6 | 一部対応 | 旧表示順序のページ読み出し |
| [conversation/_store/legacy_refusal](persistence/sqlite/conversation/_store/legacy_refusal.rs) | [persistence/sqlite/conversation/_store/legacy_refusal.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/legacy_refusal.py) | 1.0.6 | 一部対応 | 拒否履歴の明示的な修復。自動適用なし |
| [conversation/_store/lineage_tail](persistence/sqlite/conversation/_store/lineage_tail.rs) | [persistence/sqlite/conversation/_store/lineage_tail.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/lineage_tail.py) | 1.0.6 | 一部対応 | 圧縮をまたぐ重複除去と末尾ページ取得 |
| [conversation/_store/local](persistence/sqlite/conversation/_store/local.rs) | [persistence/sqlite/conversation/_store/local.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/local.py) | 1.0.6 | 一部対応 | ローカル会話の所有者とセッションの対応 |
| [conversation/_store/mutation_transcript](persistence/sqlite/conversation/_store/mutation_transcript.rs) | [persistence/sqlite/conversation/_store/mutation_transcript.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/mutation_transcript.py) | 1.0.6 | 一部対応 | 履歴変更と実行中の処理を検査して巻き戻し |
| [conversation/_store/portability](persistence/sqlite/conversation/_store/portability.rs) | [persistence/sqlite/conversation/_store/portability.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/portability.py) | 1.0.6 | 一部対応 | 会話一覧とセッション情報のまとめ読み |
| [conversation/_store/prune_rewrite](persistence/sqlite/conversation/_store/prune_rewrite.rs) | [persistence/sqlite/conversation/_store/prune_rewrite.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/prune_rewrite.py) | 1.0.6 | 一部対応 | 保留行の照合と本文短縮時の競合検出 |
| [conversation/_store/rare_rows](persistence/sqlite/conversation/_store/rare_rows.rs) | [persistence/sqlite/conversation/_store/rare_rows.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/rare_rows.py) | 1.0.6 | 一部対応 | 低頻度の行を検索する補助索引 |
| [conversation/_store/rewind](persistence/sqlite/conversation/_store/rewind.rs) | [persistence/sqlite/conversation/_store/rewind.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/rewind.py) | 1.0.6 | 一部対応 | 利用者発話からの巻き戻し。複合ターンは保留 |
| [conversation/_store/search](persistence/sqlite/conversation/_store/search.rs) | [persistence/sqlite/conversation/_store/search.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/search.py) | 1.0.6 | 一部対応 | 全文検索と日本語などの部分一致検索 |
| [conversation/_store/sessions](persistence/sqlite/conversation/_store/sessions.rs) | [persistence/sqlite/conversation/_store/sessions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/sessions.py) | 1.0.6 | 一部対応 | セッション状態、メタデータとアーカイブ |
| [conversation/_store/stored_reads](persistence/sqlite/conversation/_store/stored_reads.rs) | [persistence/sqlite/conversation/_store/stored_reads.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/stored_reads.py) | 1.0.6 | 一部対応 | 転送先とセッション選択用の読み出し |
| [conversation/_store/timeline](persistence/sqlite/conversation/_store/timeline.rs) | [persistence/sqlite/conversation/_store/timeline.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/timeline.py) | 1.0.6 | 一部対応 | 会話タイムラインの発話移動とプレビュー |
| [conversation/_store/titles](persistence/sqlite/conversation/_store/titles.rs) | [persistence/sqlite/conversation/_store/titles.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/titles.py) | 1.0.6 | 一部対応 | タイトルの付与と解決 |
| [conversation/_store/transcript_repair](persistence/sqlite/conversation/_store/transcript_repair.rs) | [persistence/sqlite/conversation/_store/transcript_repair.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/transcript_repair.py) | 1.0.6 | 一部対応 | 保存内容の照合とトランザクション内での行修復 |
| [conversation/_store/usage](persistence/sqlite/conversation/_store/usage.rs) | [persistence/sqlite/conversation/_store/usage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/_store/usage.py) | 1.0.6 | 一部対応 | トークン数とキャッシュの記録。課金なし |
| [conversation/lineage](persistence/sqlite/conversation/lineage.rs) | [persistence/sqlite/conversation/lineage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/lineage.py) | 1.0.6 | 一部対応 | 圧縮に伴うセッション継承と同時追記の反映 |
| [conversation/search](persistence/sqlite/conversation/search.rs) | [persistence/sqlite/conversation/search.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/search.py) | 1.0.6 | 一部対応 | 会話検索のリポジトリ実装 |
| [conversation/usage](persistence/sqlite/conversation/usage.rs) | [persistence/sqlite/conversation/usage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/usage.py) | 1.0.6 | 一部対応 | トークン使用量の同期記録 |
| [conversation/usage_analytics](persistence/sqlite/conversation/usage_analytics.rs) | [persistence/sqlite/conversation/usage_analytics.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/conversation/usage_analytics.py) | 1.0.6 | 一部対応 | 利用量の集計。料金計算なし |
| [authority/_admission_media](persistence/sqlite/authority/_admission_media.rs) | [persistence/sqlite/authority/_admission_media.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_admission_media.py) | 1.0.6 | 一部対応 | 受付時のメディア参照管理 |
| [authority/_admission_owner](persistence/sqlite/authority/_admission_owner.rs) | [persistence/sqlite/authority/_admission_owner.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_admission_owner.py) | 1.0.6 | 一部対応 | 実行所有者の検証と一括遷移 |
| [authority/_admission_store](persistence/sqlite/authority/_admission_store.rs) | [persistence/sqlite/authority/_admission_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_admission_store.py) | 1.0.6 | 一部対応 | 受付の重複排除と順序制御 |
| [authority/_binding_api](persistence/sqlite/authority/_binding_api.rs) | [persistence/sqlite/authority/_binding_api.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_binding_api.py) | 1.0.6 | 一部対応 | API経路の予約と照合 |
| [authority/_binding_history](persistence/sqlite/authority/_binding_history.rs) | [persistence/sqlite/authority/_binding_history.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_binding_history.py) | 1.0.6 | 一部対応 | 履歴アクセスの所有者照合 |
| [authority/_local](persistence/sqlite/authority/_local.rs) | [persistence/sqlite/authority/_local.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_local.py) | 1.0.6 | 一部対応 | ローカル経路の予約と切替 |
| [authority/_local_migration](persistence/sqlite/authority/_local_migration.rs) | [persistence/sqlite/authority/_local_migration.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_local_migration.py) | 1.0.6 | 一部対応 | 旧セッションとの関連付け |
| [authority/_mutation](persistence/sqlite/authority/_mutation.rs) | [persistence/sqlite/authority/_mutation.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_mutation.py) | 1.0.6 | 一部対応 | 世代と更新番号の照合、履歴巻き戻し、変更の再送処理 |
| [authority/_mutation_publish](persistence/sqlite/authority/_mutation_publish.rs) | [persistence/sqlite/authority/_mutation_publish.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_mutation_publish.py) | 1.0.6 | 一部対応 | ローカル履歴の分岐・リセット。実行中の分岐は保留 |
| [authority/_queue_hold](persistence/sqlite/authority/_queue_hold.rs) | [persistence/sqlite/authority/_queue_hold.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_queue_hold.py) | 1.0.6 | 一部対応 | 待機キューの保留制御 |
| [authority/_runtime](persistence/sqlite/authority/_runtime.rs) | [persistence/sqlite/authority/_runtime.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_runtime.py) | 1.0.6 | 一部対応 | 実行世代の検証と処理記録の照会 |
| [authority/_runtime_ends](persistence/sqlite/authority/_runtime_ends.rs) | [persistence/sqlite/authority/_runtime_ends.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_runtime_ends.py) | 1.0.6 | 一部対応 | 終了条件と切断処理 |
| [authority/_runtime_guards](persistence/sqlite/authority/_runtime_guards.rs) | [persistence/sqlite/authority/_runtime_guards.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_runtime_guards.py) | 1.0.6 | 一部対応 | 操作前の実行状態検査 |
| [authority/_runtime_picks](persistence/sqlite/authority/_runtime_picks.rs) | [persistence/sqlite/authority/_runtime_picks.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_runtime_picks.py) | 1.0.6 | 一部対応 | モデル選択の保留とポリシー更新 |
| [authority/_runtime_retirement](persistence/sqlite/authority/_runtime_retirement.rs) | [persistence/sqlite/authority/_runtime_retirement.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/_runtime_retirement.py) | 1.0.6 | 一部対応 | 廃止済みセッションの再利用防止 |
| [authority/admissions](persistence/sqlite/authority/admissions.rs) | [persistence/sqlite/authority/admissions.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/admissions.py) | 1.0.6 | 一部対応 | 受付・実行・結果保存。ホスト側承認は未接続 |
| [authority/bindings](persistence/sqlite/authority/bindings.rs) | [persistence/sqlite/authority/bindings.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/bindings.py) | 1.0.6 | 一部対応 | セッションと経路の対応管理 |
| [authority/runtime](persistence/sqlite/authority/runtime.rs) | [persistence/sqlite/authority/runtime.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/runtime.py) | 1.0.6 | 一部対応 | 実行権限と変更処理。所有権の取得はホスト側で提供 |
| [authority/state_compat](persistence/sqlite/authority/state_compat.rs) | [persistence/sqlite/authority/state_compat.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/state_compat.py) | 1.0.6 | 一部対応 | SQLite状態の互換性判定 |
| [authority/subagents](persistence/sqlite/authority/subagents.rs) | [persistence/sqlite/authority/subagents.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/authority/subagents.py) | 1.0.6 | 一部対応 | 子エージェントの状態管理。推論の自動起動なし |
| [_dashboard_procs](persistence/sqlite/_dashboard_procs.rs) | [persistence/sqlite/_dashboard_procs.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_dashboard_procs.py) | 1.0.6 | 一部対応 | 一時ポートのサーバー引数判定 |
| [_state/common](persistence/sqlite/_state/common.rs) | [persistence/sqlite/_state/common.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/common.py) | 1.0.6 | 一部対応 | ファイル識別と索引再構築の排他 |
| [_state/darwinfds](persistence/sqlite/_state/darwinfds.rs) | [persistence/sqlite/_state/darwinfds.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/darwinfds.py) | 1.0.6 | 一部対応 | macOSのファイル使用状況 |
| [_state/dbfile](persistence/sqlite/_state/dbfile.rs) | [persistence/sqlite/_state/dbfile.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/dbfile.py) | 1.0.6 | 一部対応 | DBヘッダー検査と破損ファイル退避 |
| [_state/errors](persistence/sqlite/_state/errors.rs) | [persistence/sqlite/_state/errors.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/errors.py) | 1.0.6 | 一部対応 | SQLiteエラー分類 |
| [_state/guard](persistence/sqlite/_state/guard.rs) | [persistence/sqlite/_state/guard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/guard.py) | 1.0.6 | 一部対応 | DB操作の事前検査 |
| [_state/health](persistence/sqlite/_state/health.rs) | [persistence/sqlite/_state/health.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/health.py) | 1.0.6 | 一部対応 | 破損検知の保持 |
| [_state/holders](persistence/sqlite/_state/holders.rs) | [persistence/sqlite/_state/holders.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/holders.py) | 1.0.6 | 一部対応 | ファイルを開いているプロセスの確認 |
| [_state/lockguard](persistence/sqlite/_state/lockguard.rs) | [persistence/sqlite/_state/lockguard.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/lockguard.py) | 1.0.6 | 一部対応 | 読取トランザクションで保護。OFD非対応 |
| [_state/lockowners](persistence/sqlite/_state/lockowners.rs) | [persistence/sqlite/_state/lockowners.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/lockowners.py) | 1.0.6 | 一部対応 | ロック所有者の照合 |
| [_state/packed_rows](persistence/sqlite/_state/packed_rows.rs) | [persistence/sqlite/_state/packed_rows.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/packed_rows.py) | 1.0.6 | 一部対応 | JSON行の分割読取 |
| [_state/readpool](persistence/sqlite/_state/readpool.rs) | [persistence/sqlite/_state/readpool.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/readpool.py) | 1.0.6 | 一部対応 | 用途別読取接続の上限管理 |
| [_state/repair](persistence/sqlite/_state/repair.rs) | [persistence/sqlite/_state/repair.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/repair.py) | 1.0.6 | 一部対応 | オフラインでの索引修復 |
| [_state/write](persistence/sqlite/_state/write.rs) | [persistence/sqlite/_state/write.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_state/write.py) | 1.0.6 | 一部対応 | 書き込み待ちとコミット後処理 |
| [admin/_backup](persistence/sqlite/admin/_backup.rs) | [persistence/sqlite/admin/_backup.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_backup.py) | 1.0.6 | 一部対応 | 期限付きバックアップと世代検証 |
| [admin/_base](persistence/sqlite/admin/_base.rs) | [persistence/sqlite/admin/_base.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_base.py) | 1.0.6 | 一部対応 | 保守操作の所有権と排他 |
| [admin/_doctor](persistence/sqlite/admin/_doctor.rs) | [persistence/sqlite/admin/_doctor.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_doctor.py) | 1.0.6 | 一部対応 | 整合性診断とWALの検査 |
| [admin/_lost_and_found](persistence/sqlite/admin/_lost_and_found.rs) | [persistence/sqlite/admin/_lost_and_found.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_lost_and_found.py) | 1.0.6 | 一部対応 | 救出した行の分類と履歴照合 |
| [admin/_maintenance](persistence/sqlite/admin/_maintenance.rs) | [persistence/sqlite/admin/_maintenance.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_maintenance.py) | 1.0.6 | 一部対応 | 索引再構築と保守操作 |
| [admin/_reconcile](persistence/sqlite/admin/_reconcile.rs) | [persistence/sqlite/admin/_reconcile.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_reconcile.py) | 1.0.6 | 一部対応 | スキーマの差異確認と補完 |
| [admin/_recovery](persistence/sqlite/admin/_recovery.rs) | [persistence/sqlite/admin/_recovery.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_recovery.py) | 1.0.6 | 一部対応 | 別DBへの会話救出。破損ページの直接解析なし |
| [admin/_schema_history](persistence/sqlite/admin/_schema_history.rs) | [persistence/sqlite/admin/_schema_history.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/_schema_history.py) | 1.0.6 | 一部対応 | スキーマ変更履歴 |
| [admin/profile_repair](persistence/sqlite/admin/profile_repair.rs) | [persistence/sqlite/admin/profile_repair.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/profile_repair.py) | 1.0.6 | 一部対応 | プロファイル単位の修復 |
| [admin/store](persistence/sqlite/admin/store.rs) | [persistence/sqlite/admin/store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/admin/store.py) | 1.0.6 | 一部対応 | 管理インターフェースの公開 |
| [gateway/_delivery_ledger](persistence/sqlite/gateway/_delivery_ledger.rs) | [persistence/sqlite/gateway/_delivery_ledger.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_delivery_ledger.py) | 1.0.6 | 一部対応 | 未配送の記録と再試行の判定 |
| [gateway/_local_lineage](persistence/sqlite/gateway/_local_lineage.rs) | [persistence/sqlite/gateway/_local_lineage.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_local_lineage.py) | 1.0.6 | 一部対応 | ローカル経路の引継ぎ |
| [gateway/_routes](persistence/sqlite/gateway/_routes.rs) | [persistence/sqlite/gateway/_routes.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_routes.py) | 1.0.6 | 一部対応 | 廃止済み経路への書き戻し防止 |
| [gateway/routing](persistence/sqlite/gateway/routing.rs) | [persistence/sqlite/gateway/routing.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/routing.py) | 1.0.6 | 一部対応 | 経路の保存・復旧。未使用セッションの物理削除は保留 |
| [housekeeping/_retirement](persistence/sqlite/housekeeping/_retirement.rs) | [persistence/sqlite/housekeeping/_retirement.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/_retirement.py) | 1.0.6 | 一部対応 | 期限切れの受付記録と経路の整理 |
| [long_read](persistence/sqlite/long_read.rs) | [persistence/sqlite/long_read.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/long_read.py) | 1.0.6 | 一部対応 | WALとファイルの同一性を確認した長時間読取 |
| [services](persistence/sqlite/services.rs) | [persistence/sqlite/services.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/services.py) | 1.0.6 | 一部対応 | 初期化を伴わないDB状態確認 |
| [_holder](persistence/sqlite/_holder.rs) | [persistence/sqlite/_holder.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_holder.py) | 1.0.6 | 一部対応 | DB世代と破損を照合する接続管理 |
| [_registry](persistence/sqlite/_registry.rs) | [persistence/sqlite/_registry.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_registry.py) | 1.0.6 | 一部対応 | パス別の共有接続と再取得 |
| [_schema](persistence/sqlite/_schema.rs) | [persistence/sqlite/_schema.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/_schema.py) | 1.0.6 | 一部対応 | 既存Rustスキーマの確認と補完 |
| [gateway/_hosted_rooms_common](persistence/sqlite/gateway/_hosted_rooms_common.rs) | [persistence/sqlite/gateway/_hosted_rooms_common.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_hosted_rooms_common.py) | 1.0.6 | 一部対応 | ルーム共通の検証とエラー |
| [gateway/_hosted_rooms_legacy_import](persistence/sqlite/gateway/_hosted_rooms_legacy_import.rs) | [persistence/sqlite/gateway/_hosted_rooms_legacy_import.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_hosted_rooms_legacy_import.py) | 1.0.6 | 一部対応 | 旧ルームのローカル取り込み。特殊な主キーは未対応 |
| [gateway/_hosted_rooms_schema](persistence/sqlite/gateway/_hosted_rooms_schema.rs) | [persistence/sqlite/gateway/_hosted_rooms_schema.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_hosted_rooms_schema.py) | 1.0.6 | 一部対応 | ルーム・参加者・イベントのテーブル初期化 |
| [gateway/_hosted_store](persistence/sqlite/gateway/_hosted_store.rs) | [persistence/sqlite/gateway/_hosted_store.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_hosted_store.py) | 1.0.6 | 一部対応 | 共有DBと個別DBの管理 |
| [gateway/_hosted_work](persistence/sqlite/gateway/_hosted_work.rs) | [persistence/sqlite/gateway/_hosted_work.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/_hosted_work.py) | 1.0.6 | 一部対応 | 作業証跡とタスクの遷移 |
| [gateway/hosted_room_attachments](persistence/sqlite/gateway/hosted_room_attachments.rs) | [persistence/sqlite/gateway/hosted_room_attachments.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/hosted_room_attachments.py) | 1.0.6 | 一部対応 | SQLite内の添付保管と閲覧権限検査 |
| [gateway/hosted_room_driver](persistence/sqlite/gateway/hosted_room_driver.rs) | [persistence/sqlite/gateway/hosted_room_driver.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/hosted_room_driver.py) | 1.0.6 | 一部対応 | 実行権の期限・停止・復旧 |
| [gateway/hosted_room_peers](persistence/sqlite/gateway/hosted_room_peers.rs) | [persistence/sqlite/gateway/hosted_room_peers.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/hosted_room_peers.py) | 1.0.6 | 一部対応 | 接続先の予約と失効 |
| [gateway/hosted_room_policy](persistence/sqlite/gateway/hosted_room_policy.rs) | [persistence/sqlite/gateway/hosted_room_policy.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/hosted_room_policy.py) | 1.0.6 | 一部対応 | ポリシーの履歴復元 |
| [gateway/hosted_room_replicas](persistence/sqlite/gateway/hosted_room_replicas.rs) | [persistence/sqlite/gateway/hosted_room_replicas.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/hosted_room_replicas.py) | 1.0.6 | 一部対応 | 複製と昇降格の管理 |
| [gateway/hosted_rooms](persistence/sqlite/gateway/hosted_rooms.rs) | [persistence/sqlite/gateway/hosted_rooms.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/gateway/hosted_rooms.py) | 1.0.6 | 一部対応 | ルームの世代検査・イベント連番と移管 |
| [housekeeping/_portability](persistence/sqlite/housekeeping/_portability.rs) | [persistence/sqlite/housekeeping/_portability.py](https://github.com/NousResearch/hermes-agent/blob/572e0ff0d9e29b3c32c543b599c3516c99f78899/persistence/sqlite/housekeeping/_portability.py) | 1.0.6 | 一部対応 | 会話の書き出しと重複検査付き取り込み |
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

### ローカルのテキストAPI

同じBearerキーで `POST /v1/chat/completions`（`messages` に1件の user メッセージ）と `POST /v1/responses`（`input` に文字列または1件の user メッセージ）を利用できます。本文は文字列のみです。モデル指定は `amateras`、`stream` と `store` は false のみ受け付けます。いずれも省略可能です。履歴やツール指定は受け付けません。

実行には Runs と同じ承認設定、実行記録、Idempotency-Key を使います。承認待ちまたは30秒を超える場合は HTTP 202 で実行IDを返します。再送せず `GET /v1/runs/{run_id}` で状態を確認してください。

### 外部検索とモデル設定

Rustライブラリの `tools::web_tools` はExaのみを扱います。利用側で `WebHost` を実装し、認可、秘密情報の検出、アクセス先の制限、HTTPS通信を提供します。CLIを起動しただけでは外部検索は実行されません。

- `web_search_tool` は最大20件、各2 KiBまでの抜粋を返します。抜粋も本文もない結果は除外します。
- `web_extract_tool` は1回に最大5 URLを受け付けます。取得前と結果のURLを照合し、本文は各16 KiB、合計64 KiBを上限とします。省略処理にモデルを使いません。
- キャッシュを利用する場合はプロファイル・利用者・適用ポリシーごとに範囲を分離してください。

モデルの設定はAnthropic、Azure Foundry、Bedrock、Custom、OpenAI Codex、OpenRouter、Vertexの7種を明示登録できます。登録時に認証情報の取得、モデルの呼び出し、SDKの起動は行いません。実際の推論に必要な通信処理は別途必要です。
