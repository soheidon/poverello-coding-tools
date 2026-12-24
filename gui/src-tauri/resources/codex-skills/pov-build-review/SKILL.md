---
name: pov-build-review
description: 承認済み計画に基づく実装・テスト、独立実装レビュー、および是正実装を管理するCodex Skill。
---

# POV Build Review

## 役割と権能分離 (Separation of Powers)

- **正本計画書（Active Plan File）の解決**: Workflow開始前に同梱の `scripts/plan_cas_helper.py` を実行し、PoverelloのStable project registryとrepo内 `.plan/.active-plan.json` のCodex plan pathが一致することを確認する。ユーザーが絶対plan pathを明示した場合は `resolve --workflow pov-build-review --surface codex --plan "<path>"`、それ以外は `resolve --workflow pov-build-review --surface codex` を使う。`--plan` の明示値はregistry登録値と一致しなければならず、cwd・別登録plan・旧active slotへfallbackしない。成功JSONの `repo_root`、`plan_path`、`sha256_hash`、`checkpoint_state` をこのworkflowの対象情報として使う。
- registry/mirror不一致、plan欠落、path境界違反、reparse point、Codex role設定不正などhelperの解決エラー時は `BLOCKED — PLAN RESOLUTION FAILED` と原因を報告して停止する。利用可能なfile helperだけで停止判断する。

- **実装主体 (Implementer)**: 承認済み正本計画書（`.plan/<name>.md` 等）の範囲内でコード変更およびテストを実施し、実装履歴を計画書に記録する。
- **Reviewer (検査担当)**: 実装差分および計画書を完全な読み取り専用（Read-Only）として検査し、合否判定（`APPROVED` / `REQUEST_CHANGES`）と具体的根拠付き指摘のみを返す。**Reviewer 自身によるコード・計画書の直接変更は禁止される**。
- **Reviser (是正担当)**: 指摘事項に基づき最小限の是正実装を行い、回帰テストを実施する。
- **Role assignmentの実行**: `resolve` が確認する `CODEX_HOME/pov-review-settings.json` の `workflow_role_assignments.codex` にあるCodex Planner/Reviser割当を使う。設定が未設定・不正・競合中なら停止し、旧mirror roleや別surfaceへfallbackしない。`.active-plan.json` の旧 `role_assignments` / `project_roles` は移行専用で、Workflow実行時に参照しない。Reviewer設定は既存のglobal reviewer設定から独立して解決する。
- レビュー完了後、commit、push、tag、release等は行わずに停止する。

## 共通契約

- **正本計画書への全ライフサイクル記録 (Audit Trail)**: 実装内容、変更ファイル一覧、テスト結果、レビュー判定、是正履歴を正本計画書末尾の「Execution History & Audit Trail」セクションへ時系列で漏れなく記録する。
- 実装前に承認済み正本計画書を確認し、その範囲内のみを変更する。
- テスト未実行・実行不能・結果不明の項目をPASSとみなさない。
- 実装レビューで指摘されたblocking findingに対して最小限の是正を行い、回帰テストを実施する。
- レビュー承認はcommit、push、tag、release、deployの許可ではない。

## 実行効率最適化ルール

既存のPlan→Review→Implement→Review→Correctiveの工程、Reviewer構成、承認条件、安全制約を維持した上で、以下の実行効率ルールを適用する。

- **コマンド実行**:
  - 短時間で完了すると見込まれるコマンドは、可能な範囲で同期的に結果を受け取る。
  - 長時間処理は非同期実行してよいが、短い間隔で繰り返し状態確認しない。
  - 完了通知を利用できる場合は通知を優先する。
  - 実行中であることを知らせるだけの応答やツール操作を繰り返さない。
- **ファイル操作**:
  - 編集前に必要なファイル範囲をまとめて読み込む。
  - 変更されていないファイルの同一範囲を繰り返し読み込まない。
  - 編集失敗時は対象箇所だけ再確認する。
  - ファイルの同一性や更新有無を確認する必要がある場合は、既存の整合性検証を省略しない。
- **テスト**:
  - 実装途中は変更対象に直接関連するテストを優先する。
  - レビュー前には必要なビルド・検証を完了させる。
  - 最終承認ゲートでは既存計画が要求するテスト一式を実行する。
  - 全件テストを再実行するのは、変更の影響範囲が拡大した場合や検証上必要な場合とする。
- **レビュー・是正**:
  - Reviewerが指摘したFindingを一覧化する。
  - 同じレビューで得られた指摘を可能な限り一括修正する。
  - 関連テストを通過してから再レビューを依頼する。
  - 既存契約で必要なレビューは省略しない。
  - 承認済みの変更を再度全面レビューする必要がある場合は、その理由を明確にする。
- **ログ・監査**:
  - コマンドの正常終了時は要約結果を確認し、長大なログ全文を毎回コンテキストに取り込まない。
  - 失敗時には詳細ログを参照できるようにする。
  - 監査記録は欠落させず、許可された範囲で工程・サイクル単位に集約する。
  - 監査上必要な時刻・判定・Finding・実行結果は維持する。

## チェックポイント保存と作業再開ルール

Active Plan File（`.plan/<name>.md`）を作業状態の永続的正本（Ground Truth）とし、会話履歴に依存しない作業再開およびコンテキスト最適化を行う。

- **チェックポイントの保存領域**:
  正本計画書の `## Poverello Execution Checkpoint`（`<!-- POVERELLO-CHECKPOINT:START -->` ... `<!-- POVERELLO-CHECKPOINT:END -->`）領域はhelperで管理する。helperが既存の本文・監査ログを保持したうえで更新するため、直接編集や削除・要約をしない。
- 各工程境界では `plan_cas_helper.py commit` を使い、共有plan lockの下でexpected SHA-256検証、候補本文の適用（必要時）、監査行追記、Plan Revision計算、checkpoint更新、原子的置換を一括実行する。返却された `sha256_hash` を次の `--expected-sha256` に使う。個別Tauri APIは呼び出さない。
- **保存タイミング**:
  ツール操作ごとではなく、以下の主要な工程境界（Stage Transitions）でのみ保存する：
  1. 実装開始前確認完了時
  2. 実装完了時（局所テスト通過後）
  3. 実装レビュー判定確定時
  4. 是正実装・検証完了時
  5. 完了（COMPLETED）または安全停止（HALTED）時
- **記録内容**: helperが保存する `Checkpoint Version`、`Workflow: pov-build-review`、`Status`、`Last Completed`、`Next Action`、`Repository`、`Active Plan`、チェックポイント領域を除く `Plan Revision`、`Workflow Run ID`、`Operation ID`、`Timestamp` を使う。変更ファイル、検証結果、reviewer/Finding詳細は監査行のNotesと計画本文に記録し、helperが持たないcheckpoint fieldを作らない。
- **作業再開手順 (Resumption)**:
  実装開始時、Active Plan Fileのチェックポイントを確認する：
  1. リポジトリ同一性・計画ファイルパス・ハッシュ整合性を確認する。
  2. 保存されたReviewer構成、未解決Finding、変更ファイル状態を照合する。
  3. 直前完了工程（`Last Completed`）に基づき、完了済みの実装や検証をスキップし、`Next Action`（例: レビューまたは是正）から安全に再開する。
  4. リポジトリ不一致、計画の外部変更、チェックポイント破損、状態不明、未解決Blocking Finding残存時は推測でやり直さず安全に停止する。
- **コンテキスト読込削減 (Context Optimization)**:
  1. 過去の会話履歴全文や長大な監査ログを毎回再読込しない。
  2. Active Plan Fileのチェックポイントおよび現在の工程に必要なセクションのみを取得して作業を進める。
  3. 正常終了したコマンドは終了コードと要約を確認し、長大な標準出力全文をコンテキストに取り込まない。

## レビュー方式と並列レビュー契約

1. **レビュー方式（review_mode）の解決**:
   - 作業開始前に `resolve --workflow pov-build-review --surface codex [--plan "<absolute_path>"]` でplanとroleを解決する（状態一覧: `NONE`, `DIFFERENT_WORKFLOW`, `MISSING_PLAN_REVISION`, `MISSING_BINDING`, `TARGET_MISMATCH`, `RESUMABLE`, `COMPLETED`, `REVISION_MISMATCH`, `HALTED`, `MALFORMED_OR_DUPLICATE`）。`checkpoint_state == NONE` の新規開始時だけ、返却された `sha256_hash` と新しいUUIDを使って `start --workflow pov-build-review --surface codex --expected-sha256 "<sha256>" --actor codex_session --notes "Start pov-build-review" --workflow-run-id "<run_uuid>" --operation-id "<operation_uuid>"` を実行する。再開時は `verify --workflow pov-build-review --surface codex` が `RESUMABLE`（`Status != COMPLETED` かつ `Status != HALTED`）の場合だけ続行し、同じrun IDを使用する。`COMPLETED` は終端・非再開状態であり、`verify` および `commit` は拒否される。`COMPLETED`・`DIFFERENT_WORKFLOW`・`MISSING_PLAN_REVISION` を新規開始するには `--archive-prior` で履歴を退避する（`MISSING_BINDING` / `TARGET_MISMATCH` ではarchive/start不可）。その他の不整合では停止し、自動修復しない。Planner/Reviser割当はhelperが検証し、Reviewer/review modeは既存のglobal reviewer設定から取得する。
   - 各工程のcandidate反映と監査/checkpoint保存は `commit --workflow pov-build-review --expected-sha256 "<current_sha256>" ... [--body-file "<candidate>"]` を使う。`start` または `verify` が返した同じ `workflow_run_id` を引き継ぎ、各応答の `sha256_hash` を次回CAS期待値にする。revision不一致、run不一致、対象変更、lock/CAS失敗時は完了扱いにせず停止する。
   - `--body-file` を使うとき、helperが正本の既存audit/checkpointをcandidateへ安全に引き継ぐ。不一致・部分欠落を検知した場合は停止し、正本を上書きしない。

   - 実装レビュー担当Reviewerは `build_reviewers`（または `review_mode`）に基づいて解決し、4区分に従ってレビュー工程を実行する：
     - `codex_self_only`: Codexの同一セッション内で自己レビューを実施する。外部Reviewerは起動せず、「外部独立レビュー: SKIPPED (review_mode: codex_self_only)」と記録する。追加の `codex exec` は起動しない。
     - `external_only`: Codex自己レビューをスキップし、設定された外部Reviewer（DeepSeek / Gemini）による独立レビューのみをディスパッチャー経由で実施する。
     - `codex_plus_external`: Codexの同一セッション内自己レビューと、選択された外部Reviewer（DeepSeek / Gemini）による独立レビューの両方を実施する。実行順序は設定上の優先Reviewer（priority_reviewer）から独立させ、一方がREQUEST_CHANGESであっても他方を省略しない。自己レビューは本セッション内で直接実施し、追加の `codex exec` は起動しない。両方の結果を別々に記録し、全Reviewer完了後に判定を統合・裁定する。
     - `none`: ユーザーの明示的選択によりレビュー工程を省略し、「レビュー状態: SKIPPED_BY_USER」と記録する。
   - 旧バージョンからの移行直後で `unconfirmed_migration == true` の場合は、ユーザーがGUIで確認・保存するまで外部Reviewerを自動起動しない（未確認での自動実行防止）。
   - `gemini_cli_enabled == false` の場合は、設定ファイル内に `reviewers.gemini: true` が残存していても実効Reviewer候補（effective reviewer set）から Gemini を除外し、ディスパッチャーへ Gemini を渡さない。
   - 実効外部Reviewer（`deepseek`, オプション有効時かつ選択時のみ `gemini`）を確認する。Codex CLIは外部Reviewer候補に含まれず、ディスパッチャーへ渡さない。外部レビュー有効時に0件選択時は外部 Reviewer を起動せず、外部独立レビュー結果を `REVIEW_SKIPPED` として実装完了ゲートで停止する（APPROVEDと主張しない）。

2. **送信前同意（Pre-send Consent）**:
   - 外部独立レビューを実行する場合、レビュー対象ファイル一覧、変更差分、ファイル数、合計サイズ、SHA-256ダイジェスト、送信先CLI、read-only制約を提示し、送信前の明示的同意を得る。
   - `.git`、認証・秘密情報、`.env`、巨大生成物、symlink/reparse はスナップショットから除外する。
   - 同意が得られない場合は Reviewer を起動せず `REVIEW_SKIPPED` として停止する。

3. **安全なディスパッチ**:
   - 外部独立レビューを実行する場合は、Windows環境では同梱の `scripts/codex-review-dispatcher.ps1`、macOS/Linux環境では同梱の `scripts/codex_review_dispatcher.py`（`python3 "<skill_dir>/scripts/codex_review_dispatcher.py" --snapshot-dir ... --reviewers ...`）を通じて固定CLI・固定引数・read-onlyスナップショットで実行する。
   - `codex` は外部Reviewerとして受け付けず、ディスパッチャーへ渡さない。
   - スナップショットおよびその全配下ファイルの symlink/reparse point を再帰検証し、外部参照や脱出経路が存在する場合は即座に実行拒否する。
   - Windows環境ではプロセスを `CREATE_SUSPENDED` で生成し、親パイプハンドルの継承制御を行ったうえで Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) に割り当てた後に `ResumeThread` で実行する。タイムアウト・キャンセル・異常終了時は `TerminateJobObject` により子孫プロセスを含めて確実に強制終了し、回収を確認する（終了未確認時は自動再試行せず結果不明として停止）。
   - Gemini CLI は、公式sandboxが実効的に検証されない限り起動せず、即座に `UNAVAILABLE` として報告する。モデルは `gemini-2.5-pro` または `gemini-2.5-flash` のみを受け付ける。
   - DeepSeek Harness は公式headless仕様（位置引数タスク: `dsh --profile headless <prompt>`）に従い、読み取り専用の実行制約が検証されない限り起動せず即座に `UNAVAILABLE` として報告する。未対応のCLIフラグ（`--model`, `--reasoning-effort`, `--permission-mode`, `--approval-policy`）は渡さない。
   - stdoutは各1 MiBでキャップし、stderr本文（推論・トークン等）は保存・返却しない。

4. **結果の統合と判定（§19 裁定契約）**:
   - Codex自身のセッション内自己レビュー判定と、外部Reviewerによる独立レビュー判定は報告上も明確に分離して記録する。
   - 自己レビュー結果を外部独立承認へすり替えない。
   - 各Reviewerの有効な最終判定（`APPROVED` または `REQUEST_CHANGES`）が揃った場合にのみ判定を統合・裁定する。
   - 外部Reviewerのいずれかが失敗・timeout・unavailable・truncated（1 MiB超過）・未実行の場合、バッチ全体を `INCOMPLETE` とし、優先Reviewerの設定にかかわらず承認としない。
   - **判定一致**: 全Reviewerの有効判定が一致した場合、その判定を採用する。
   - **判定不一致の裁定**: 全有効判定が揃った上で判定が食い違う場合、実効Reviewer集合に含まれる `priority_reviewer` の判定を採用する。
   - **Blocking 指摘等のオーバーライド禁止**: いずれかのReviewerに未解決の具体的Blocking Finding、セキュリティ違反、必須受入テスト失敗、または計画上の非免除条件がある場合、priority reviewer が `APPROVED` であっても全体判定を `APPROVED` にできない（`REQUEST_CHANGES` または `INCOMPLETE`）。priorityで無視できる指摘は、具体的根拠に基づき非Blockingと判断された指摘のみとする。
   - 優先されなかったReviewerの判定、指摘事項、重大度、根拠はすべて維持し、最終報告やログから削除・隠蔽しない。

## 進行手順

1. **実装とテスト**: 承認済み計画に従って実装し、テストを実行・記録する。
2. **レビュー工程**:
   - `pov-review-settings.json` の `review_mode` を解決する。
   - `codex_self_only`: セッション内でCodex自己レビューを実施し、結果を記録する。
   - `external_only`: スナップショットを合成し、送信前同意を得た上でディスパッチャー経由で外部独立レビューを実行・記録する。
   - `codex_plus_external`: セッション内自己レビューおよびディスパッチャー経由の外部独立レビューの双方を実行・記録し、全件完了後に判定を統合・裁定する（一方がREQUEST_CHANGESでも他方を省略しない）。
   - `none`: レビューを省略（`SKIPPED_BY_USER`）として記録する。
3. **是正**: 必要に応じて是正計画を立て、最小限の修正と再テスト・再レビューを行う。
4. **停止**: 完了判定を記録して停止する。
