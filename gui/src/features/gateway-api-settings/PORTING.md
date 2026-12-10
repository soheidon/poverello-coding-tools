# Gateway API Settings Porting Guide (`gateway-api-settings`)

他の Tauri アプリ開発時に、Poverello の Gateway「API 設定」部分（プロバイダ別 API キー・環境変数名・モデル割り当て・表示切替・OpenRouter モデルセット管理／並替え・カスタム Gateway プロファイル管理・Ollama ローカル設定）をそのままコピーして移植するためのガイドです。

---

## 1. コピー対象ファイル

### Backend (Rust)
- `gui/src-tauri/src/gateway_api_settings/` フォルダ一式:
  - `mod.rs` — サブモジュール統合・公開 API re-export
  - `host.rs` — **親アプリ接続アダプター（移植先で差し替える唯一の Rust ファイル）**
  - `api_keys.rs` — `set_env_api_key_with` / `set_env_api_key_setx`、環境変数名バリデーション、`apply_update_provider_api_key_env`、`check_all_api_keys_core`
  - `models_and_visibility.rs` — `validate_and_apply_set_model_upstream`、`apply_set_provider_hidden`
  - `openrouter_profiles.rs` — OpenRouter モデルセットの追加／削除／リネーム／並替え／表示切替／有効化
  - `gateway_profiles.rs` — カスタム Gateway プロファイルの検証／保存／選択／複製／削除／表示切替
  - `ollama.rs` — `validate_ollama_loopback_endpoint`、`list_ollama_models_core`、`apply_update_claude_code_third_party`
- OpenRouter モデル一覧取得（任意: OpenRouter を使う場合）:
  - `gui/src-tauri/src/openrouter.rs`（`openrouter_get_models` コマンド）

### Frontend (React / TypeScript)
- `gui/src/features/gateway-api-settings/` フォルダ一式:
  - `index.ts` — 公開エントリポイント
  - `types.ts` — Gateway API 設定専用 TypeScript 型定義
  - `client.ts` — **IPC 接続アダプター（`GatewayApiSettingsClient` / `tauriGatewayApiSettingsClient` / `GatewayApiSettingsClientProvider`）**
  - `i18n.ts` — **翻訳接続アダプター（`useGatewayApiTranslation` / `REQUIRED_GATEWAY_API_I18N_KEYS`）**
  - `ApiKeyPanel.tsx` — 統合パネル（`client` / `enabledProviders` / `showOpenRouter` / `showOllamaSection` / `showGatewayProfiles` Props 対応）
  - `OpenRouterProviderSection.tsx` — OpenRouter 認証・D&D 並替えセクション
  - `OpenRouterModelSetCard.tsx` — OpenRouter モデルセットカード
  - `OpenRouterModelSelector.tsx` — モデル検索・キャッシュ・保存キュー（`getOpenRouterModelsCached`, `parsePerMillionUsd` 公開）
  - `GatewayProfileSection.tsx` — カスタム Gateway プロファイルセクション
  - `reorderProfiles.ts` — D&D 並替えオーケストレーションヘルパー
- 参照する純粋ヘルパー・型ファイル（Frontend）:
  - `gui/src/modelCapabilities.ts`
  - `gui/src/reasoningEffort.ts`
  - `gui/src/config/modelDisplayNames.ts`
  - `gui/src/config/builtinOpenRouter.ts`
  - `gui/src/types/openrouter.ts`（`OpenRouterModel`, `OpenRouterModelsResult`）
  - `gui/src/types/orchestrator.ts`（`GatewayConfig.orchestrator?` 用の `OrchestratorConfig` 型。移植先で不要なら `types.ts` 側で `unknown` へ置換またはフィールド削除可）
  - `gui/src/types.ts`（`ClaudeCodeProviderSection`, `ClaudeCodeRootSection`, `McpConfig`, `ServerConfig` 型。移植先で不要なら `types.ts` 側で最小型または `unknown` へ置換可）

---

## 2. 移植先で差し替えるアダプター（最小実装例）

| レイヤー | ファイル | 移植先での対応 |
|---|---|---|
| Rust Host | `gateway_api_settings/host.rs` | `ApplyOutcome`, `GatewayConfigResponse`, `GatewayProfile`, `OpenRouterProfile`, `ApiKeyStatus`, `ClaudeCodeThirdPartyConfig`, `resolve_api_key_env_var`, `load_gateway_config`, `build_laguna_profile`, `model_routing` / `set_model_upstream` ヘルパーを移植先へ繋ぐ |
| Frontend IPC | `features/gateway-api-settings/client.ts` | `GatewayApiSettingsClient` 実装を差し替えるか、`GatewayApiSettingsClientProvider` / `ApiKeyPanel` の `client` Props で注入する |
| Frontend i18n | `features/gateway-api-settings/i18n.ts` | `useGatewayApiTranslation()` を移植先アプリの i18n フック（または `REQUIRED_GATEWAY_API_I18N_KEYS` を満たす静的辞書）へ繋ぐ |

### `gateway_api_settings/host.rs`（最小スタブ構成例）
```rust
pub(super) use crate::{
    zai_supported_reasoning_efforts, ApiKeyStatus, ApplyOutcome, ClaudeCodeThirdPartyConfig,
    GatewayConfigResponse, GatewayProfile, OpenRouterProfile, ZAI_MODELS_THINKING_OPTIONAL,
    ZAI_PROVIDER_ID,
};

pub(super) fn resolve_api_key_env_var(var_name: &str) -> Option<String> {
    std::env::var(var_name).ok().filter(|v| !v.is_empty())
}
pub(super) fn load_gateway_config() -> Result<GatewayConfigResponse, String> {
    crate::load_gateway_config()
}
// ... build_laguna_profile / claude_routes / is_eligible_gateway_provider /
//     resolve_from_models / is_eligible_provider_model / validate_set_model_upstream_input / apply_set_model_upstream
```

### `features/gateway-api-settings/client.ts`（カスタム `GatewayApiSettingsClient` 注入例）
```tsx
import { ApiKeyPanel, tauriGatewayApiSettingsClient, type GatewayApiSettingsClient } from "./features/gateway-api-settings";

const customClient: GatewayApiSettingsClient = {
  ...tauriGatewayApiSettingsClient,
  checkAllApiKeys: () => myIpc("check_all_api_keys"),
};

<ApiKeyPanel
  config={config}
  refreshConfig={refreshConfig}
  gatewayRunning={false}
  restartGateway={async () => {}}
  client={customClient}
  enabledProviders={["deepseek", "anthropic"]}
  showOpenRouter={false}
  showOllamaSection={false}
  showGatewayProfiles={false}
/>;
```

### `features/gateway-api-settings/i18n.ts`（静的辞書フォールバック例）
```ts
import type { GatewayApiI18nKey } from "./i18n";

const DICT: Partial<Record<GatewayApiI18nKey, string>> = {
  "apiKeyPanel.header": "API Keys & Models",
  // ... REQUIRED_GATEWAY_API_I18N_KEYS の必要キーを定義
};

export function useGatewayApiTranslation() {
  return {
    t: (key: string) => DICT[key as GatewayApiI18nKey] ?? key,
    lang: "en" as const,
  };
}
```

---

## 3. 必要な依存関係・プラットフォーム要件（全 import 監査結果）

### Rust (`Cargo.toml`)
- `serde = { version = "1", features = ["derive"] }`
- `serde_json = { version = "1", features = ["preserve_order"] }`
- `reqwest = { version = "0.12", features = ["json"] }`（`ollama.rs` のローカル `/api/tags` 取得および `reqwest::Url::parse`）
- `uuid = { version = "1", features = ["v4"] }`（`openrouter_profiles.rs`, `gateway_profiles.rs` の一意 ID 採番）
- Windows 固有要件:
  - `api_keys.rs` の `set_env_api_key_setx` は `std::os::windows::process::CommandExt::creation_flags(0x08000000)`（`#[cfg(windows)]` ガード付き）および Windows `setx` コマンドを使用します。非 Windows 環境へ移植する場合は `set_env_api_key_with` にシェル設定ファイル／キーチェーン永続化クロージャを渡してください。

### Frontend (`package.json` & CSS)
- `react`
- `@tauri-apps/api`（`client.ts` 内でのみ使用）
- `@dnd-kit/core`, `@dnd-kit/sortable`, `@dnd-kit/utilities`（`OpenRouterProviderSection.tsx`, `reorderProfiles.ts` のプロファイル並替え用。OpenRouter を使わない場合は不要）
- テスト用: `vitest`, `@testing-library/react`, `@testing-library/user-event`
- CSS クラス（親アプリのスタイルシートで定義が必要）:
  - `.settings-tile`（セクションカード外枠）
  - `.btn`, `.btn-primary`（アクションボタン）
  - `.loading`（`config === null` 時のローディング表示）

---

## 4. Tauri コマンド一覧

### 本フィーチャが直接呼び出す 18 コマンド
1. `check_all_api_keys`
2. `set_env_api_key`
3. `update_provider_api_key_env`
4. `set_model_upstream`
5. `set_provider_hidden`
6. `list_ollama_models`
7. `update_claude_code_third_party_settings`
8. `openrouter_get_models`（`openrouter.rs`）
9. `add_openrouter_profile`
10. `rename_openrouter_profile`
11. `delete_openrouter_profile`
12. `reorder_openrouter_profiles`
13. `set_openrouter_profile_hidden`
14. `save_gateway_profile`
15. `select_gateway_profile`
16. `duplicate_gateway_profile`
17. `delete_gateway_profile`
18. `set_gateway_profile_hidden`

### 関連互換コマンド（本パネル外から呼ばれるが同モジュールロジックを共有）
- `activate_openrouter_profile`（`ProviderTiles.tsx` から呼び出し、`openrouter_profiles::apply_activate_openrouter_profile` を利用）
- `list_ollama_models_for_settings`（`OrchestratorSettingsPanel.tsx` から呼び出し）

---

## 5. 移植後の検証コマンド

```powershell
# Rust 単体テスト
cargo test --manifest-path gui/src-tauri/Cargo.toml --lib api_key
cargo test --manifest-path gui/src-tauri/Cargo.toml --lib openrouter_profile
cargo test --manifest-path gui/src-tauri/Cargo.toml --lib gateway_profile
cargo test --manifest-path gui/src-tauri/Cargo.toml --lib set_model_upstream
cargo test --manifest-path gui/src-tauri/Cargo.toml --lib apply_set_provider_hidden
cargo test --manifest-path gui/src-tauri/Cargo.toml --lib ollama

# Frontend 単体テスト & ビルド
Push-Location gui; npx vitest run src/features/gateway-api-settings/; Pop-Location
npm --prefix gui run build
```
