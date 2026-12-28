# Amateras Agent の開発・移植規約

このファイルはリポジトリ全体に適用する。開発担当者とCodexが同じ規約で作業する。agentic-coe は導入しない。明示的な依頼なしに別のエージェントやハーネスに委譲しない。

## 移植の基準

- Amateras Agent は [Hermes Agent](https://github.com/NousResearch/hermes-agent) の動作仕様を参照する独立したRustプロジェクト。Forkや上流履歴のマージは行わない。README、ブランド、配布物は本プロジェクト用に作成する。
- 作業開始時に [移植計画](docs/PORTING.md)、[対応台帳](dev/upstream.json)、[取り込み手順](docs/UPSTREAM.md)、[ライセンス確認記録](docs/LICENSE-REVIEW.md) と対象ブランチの最新状態を確認する。
- 台帳の baseline を参照する。パッケージ版だけで仕様を推定しない。ディレクトリ単位で対象範囲を決め、関数ごとに入出力、状態遷移、失敗時の挙動、制限値を調べる。上流と比較できるテストを用意する。
- 上流の1ファイルにRustの1ファイルを対応させる。リポジトリ直下から相対階層・ベース名を保ち（src などの接頭階層を追加しない）、例えば tools/calls.py は tools/calls.rs に置く。複数ファイルの責務を統合しない。上流に対応先のない共通基盤は native/ 等へ分離し、台帳検査の例外と理由を明示する。
- 対応台帳には上流パス、Rustパス、参照版のGit blob ID、実装状況を記す。一部分だけの移植は partial。対象範囲を検証してから ported にする。READMEの対応表には元バージョン、参照コミット、対応可否、独自変更と未対応範囲を記載し、同じPRで更新する。

## 独自拡張とビルド

- 上流に対応する処理への独自変更は、同じディレクトリに元のベース名で増分ファイルを作る。例は tools/todo_tool.rs と tools/todo_tool.patch.rs。ファイル全体の複製を避け、変更する関数だけを同じシグネチャでオーバーライドする。
- 原版の関数を foo_original、増分を patch::foo とし、呼び出し側は共通名 foo を使う。拡張から共通処理を再利用する場合は super::foo_original を呼ぶ。モジュール宣言自体を #[cfg(feature = "extended")] で制御する。台帳に patch と overrides を登録する。
- 原版は cargo build --locked --release --no-default-features --target-dir target/original で作る。パッチが物理的に存在しなくてもビルドできる状態を保つ。原版の範囲は移植済みのRust実装に限る。
- 既定の拡張版は cargo build --locked --release --features extended --target-dir target/extended で作る。差がある関数は両方の期待値を検証する。通信の制約と安全上の検査は両版で共通にする。

## 通信とライセンス

- Nousの認証、Portal、サブスクリプション、課金、中継などのサービス連携は移植しない。Nousの設定、資格情報、OAuthクライアントIDを引き継がない。上流のテレメトリ、自動更新、カタログの自動取得は実装しない。
- モデルや外部サービスへの接続は利用者の明示設定を前提とする。未設定時・失敗時に別の接続先へ自動送信しない。テストはローカルの固定入力を優先する。
- ファイル本文、親ディレクトリ、依存、テスト、素材ごとに権利表示と由来を確認する。MITの著作権・許諾表示を保持する。上流ルートのMIT表示だけで判断しない。
- MIT以外のコードや素材は採用前に、出所・版、移植可否、改変・再配布条件、必要な表示、代替案を記録し、所有者へ確認する。権利が不明なもの、未承認のものは取り込まない。依存追加・更新時は有効な依存木も確認する。

## 変更の追跡と完了条件

1. 上流追従時は python3 dev/upstream.py ../hermes-agent --ref origin/main で追加・変更・削除・改名を確認する。対応元、関連する増分、未対応ファイル、権利表示をレビューし、対象差分を個別に移植する。未判断の変更が残る間は baseline を進めない。
2. python3 dev/upstream.py と python3 dev/test_upstream.py で配置と差分検出を検証する。cargo fmt --check と、両版の cargo clippy --locked --all-targets に -D warnings を適用する。python3 dev/check_builds.py で両版のテストとパッチなしの独立ビルドを確認する。
3. 作業ブランチに実装、テスト、台帳、関連文書をコミットし、PushしてPRを作成・更新する。参照版、変更内容、互換性の差、検証結果、未検証事項を記録し、GitHub上の反映とCI状況を確認する。
4. マージとリリースはそれぞれ人が可否を判断する。承認後の実行と確認は開発担当が行う。片方の承認を他方に流用しない。
