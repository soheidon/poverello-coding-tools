[English](../SPEC.md) | [日本語](SPEC.ja.md) | [中文(简体)](SPEC.zh-CN.md) | [中文(繁體)](SPEC.zh-TW.md) | [한국어](SPEC.ko.md) | [Français](SPEC.fr.md) | [Deutsch](SPEC.de.md) | [Español](SPEC.es.md)

# SPEC: Poverello Coding Tools

> **v0.26.0：** 新增 Codex Autocode、Codex Skills & Rules 與共用 CLI Tools。Gemini 預設關閉；在 Settings > CLI Tools 啟用不會自動選取或啟動審查。安裝與驗證狀態分開。偵測 Node.js/npm，但不會自動安裝。Auto-Converge 仍隱藏，Production dispatch 已停用，Stage 2 隔離未驗證。
> **v0.26.1：** 非互動式 CLI 與 Node.js/npm 狀態檢查不會開啟主控台視窗，並在切換分頁時重用短效快取結果。Windows 程序初始化錯誤（包含 `0xC0000142`）會明確回報；使用者主動啟動的登入仍使用互動式終端機。
> **v0.26.2：** Codex Autocode 區分 Codex 在目前工作階段中的工作與外部審查器。優先審查器僅裁決有效判定之間的分歧。DeepSeek Harness 的 headless 設定與工具限制無法證明 Windows 作業系統層級的檔案系統或網路隔離。新增診斷記錄與歷史 Skill 範本的安全更新。
> **v0.27.0：** 新增依儲存庫選取 Active Plan、依介面指派 Planner / Reviser，以及在恢復前嚴格檢查身分與未解決問題的檢查點機制。新增 OpenRouter Tencent Hy4 模型與價格中繼資料；Antigravity Nerf 設定集中於 GUI，並停用舊斜線指令。尚未啟用應用程式自動更新。
> **v0.27.2：** 為 Antigravity Autocode 與 Codex Autocode 新增彼此獨立的計畫資料夾位置設定。各位置會一致地套用於計畫操作；未設定時不會暗中退回使用應用程式的工作目錄。也可直接選取現有 Markdown 計畫檔並在編輯器中開啟；畫面顯示活動計畫的絕對路徑與狀態，檔案選擇器從該計畫所在資料夾開始。
> **v0.27.3**: 為 Antigravity Autocode 與 Codex Autocode 新增彼此獨立的專案-計畫列。每個介面固定保留一個主要列，並可新增一個選用的第二列。選取 `.md` 計畫檔後，會將它關聯至包含該檔案的 Git 儲存庫；兩個介面分別儲存各自的選擇。計畫資料夾設定僅在沒有 Active Plan 時決定檔案選擇器的起始目錄，不限制可選檔案，也不定義專案根目錄。移除選用列只會清除 Poverello 中的關聯，不會刪除檔案。
> **v0.28.0**: 讓 primary 與 secondary 專案計畫槽位可平等選取，並為每個 Antigravity 專案新增獨立的 AgentOpt 控制、FAST / BALANCED / STRICT 直接預設及自訂設定編輯器。可在設定中安裝或修復受管理的 `pov-direct.md` 規則。將 GPT-6.2 Sol 加入 Codex CLI Reviewer，並將 GPT-6.2 Sol / Sol Pro / Astra / Astra Pro 加入 OpenRouter 目錄。支援的 Windows 正式版可透過 GitHub Releases 安裝簽章更新；開發版不使用更新器。

> **v0.28.7：** 將 Gateway API 設定模組化以便重用，新增確認後在 Windows 安裝 Antigravity CLI 的流程，並透過最長 10 分鐘的處理時限與 npm 記錄位置提示，提升 DeepSeek Harness CLI 安裝及更新的可診斷性。

## 概述

一個輕量級代理 + GUI 管理工具，將 Claude Desktop / Claude Code API 請求路由到多個提供者的 Anthropic 相容端點。

### 架構

```
[Claude Desktop / Cowork 3P]      [Google Antigravity]
             |                              | stdio (--mcp-server)
             v                              v
+-------------------------------------------------------------+
| Poverello Gateway (127.0.0.1:4000)                      |
| (axum 0.7 + reqwest proxy, API key check, route resolution) |
+-------------------------------------------------------------+
             |
             +---> Cloud Providers (DeepSeek / MiMo / Kimi / MiniMax / OpenRouter)

[Claude Code CLI] (active_route: "gateway")
             |
             v
+-------------------------------------------------------------+
| Poverello Gateway (127.0.0.1:4000)                      |
+-------------------------------------------------------------+
             |
             +---> Cloud Providers

[Claude Code CLI] (active_route: "ollama")
             |
             v (Loopback ANTHROPIC_BASE_URL)
+-------------------------------------------------------------+
| Ollama Local Backend (127.0.0.1:11434/v1)                   |
| (/v1/messages, thinking budget 1024, num_ctx override)      |
+-------------------------------------------------------------+
             |
             +---> Local Models (Gemma 4 / Qwen / Llama 3 / DeepSeek-R1)
```

#### 設計原則

- **Claude Code 專用本機 LLM**：Claude Code CLI 可獨立路由至本機 Ollama loopback 執行個體（`http://127.0.0.1:11434/v1`），無需 API 金鑰。透過 `claude_code.active_route`（`gateway` 或 `ollama`）控制，並與 Claude Desktop 和 MCP 完全隔離。
- **外殼模型 + 提供者選擇**：Claude Desktop 始終看到 `claude-opus-5` / `claude-sonnet-5` / `claude-haiku-4-5`。實際的 LLM 在 GUI 中選擇（DeepSeek / MiniMax / Kimi / MiMo / OpenRouter）。使用活動提供者的模型映射進行路由。
- **OpenRouter 支援**：路由到 OpenRouter 的 Anthropic 相容端點，預設使用 Poolside Laguna S/XS。專用的 thinking 模式控制（Max/On/Off）在請求時轉換為 OpenRouter 的 `reasoning` 格式。
- **僅活動提供者需要 API 金鑰**：自 v0.5.0 起，僅檢查路由表引用的提供者的 API 金鑰。非活動提供者的金鑰不需要。
- **輕量代理**：除 `model` 欄位外不修改任何內容。SSE 逐位元組轉發。
- **無損轉發**：訊息主體、工具呼叫、thinking 區塊未經修改地傳遞。
- **Windows 原生 GUI**：Tauri v2 + React 19 + TypeScript。Rust 後端，Vite + React 19 前端。
- **零外部依賴**：自 v0.3.0 起代理嵌入於 Tauri 二進位檔。不需要 Python。
- **多語言**：支援 8 種語言（en, ja, zh-CN, zh-TW, ko, fr, de, es）。將語言檔案放入 `lang/` 即可新增語言。首次啟動語言選擇器。
- **Direct DeepSeek 模型**：正規 API ID 為 `deepseek-flash` 與 `deepseek-v4-pro`；目前官方價格頁分別列為 DeepSeek-V4.1-Flash-1017 與 DeepSeek-V4-Pro-0813。兩者支援 Anthropic Messages 相容端點、工具呼叫、1M 上下文及最高 384K 輸出 token。Flash 支援視覺輸入，Pro 不支援。DeepSeek 仍接受舊 ID `deepseek-v4-flash` 與 `deepseek-v4-flash-vision-exp` 作為 Flash 別名；Poverello 內建預設使用正規 ID。官方資料對 Pro 路由與計費的說明不一致；Poverello 顯示公開費率，但無法核實單筆請求的實際模型或費用。請參閱[價格頁](https://api-docs.deepseek.com/quick_start/pricing/)與[9 月 10 日公告](https://api-docs.deepseek.com/news/news260910/)。
- **能力偵測**：從 OpenRouter API 取得即時能力旗標（`supports_image_url`、`supports_image_base64`、`supports_video_url`、`supports_video_base64`）並持久化到 config.json。
- **峰谷定價感知**：DeepSeek 與 OpenRouter 的峰值時段在本地時區顯示。
- **DeepSeek 推理與價格日曆**：Thinking 模式透過 `output_config.effort` 傳送 Low / High / Max，Normal 模式則停用推理。平日 UTC 01:00–04:00、06:00–10:00 為尖峰（中國法定假日除外）；週末與假日全天為離峰。Poverello 隨附已核驗的 2026 年中國假日與調休上班日，並顯示日曆狀態（`current` / `update_due` / `expired`）。未收錄年份會回退至一般星期／時段規則。DeepSeek 不納入 Orchestrator 成本估算。
- **MiniMax-M3 thinking 切換**：MiniMax-M3 透過 Anthropic 相容 API 支援 Thinking ON/OFF（`thinking: {"type":"adaptive"}` / `{"type":"disabled"}`）。M2.x 模型仍僅支援 thinking。啟動遷移會將現有用戶的舊版 `thinking_only` → `thinking` 轉換。
- **小米 MiMo-V2.6 支援**：MiMo-V2.6-Flash、MiMo-V2.6-Pro 與 MiMo-V2.6-Pro-UltraSpeed 新增為 Direct MiMo 提供者模型。三個模型均具備 1,000,000 權杖的上下文視窗與原生多模態支援（文字、圖像、影片）。內建預設路由：Opus 5 → `mimo-v2.6-pro`（Thinking），Sonnet 5 → `mimo-v2.6-pro`（Normal），Haiku 4.5 → `mimo-v2.6-flash`（Thinking）。MiMo 僅支援 Normal/Thinking 切換——不支援推理強度級別（`supportsReasoningEffort: false`）。
- **MiMo V2.5 向下相容**：舊版 `mimo-v2.5`、`mimo-v2.5-pro` 與 `mimo-v2.5-pro-ultraspeed` 保留其原始能力並繼續被靜態識別。未修改的歷史預設路由會在啟動時自動遷移至 V2.6；使用者自訂的路由目標、thinking 模式與 default_model 設定均會被保留。使用 `model_map` 但沒有 `models` 物件的舊版設定，將透過靜態能力解析器（`try_resolve_static_model_capabilities`）逐路由解析能力，而非回退至提供者層級的旗標，確保 V2.6 路由即使在舊版設定中也能獲得正確的影片能力。
- **回應模型識別規範化**：將上游回應（SSE 串流與非串流）中的 `model` 名稱重寫回 Anthropic 官方模型名稱。由 config.json 中的 `normalize_response_model_identity` 與執行期的 `AtomicBool` 控制。提供獨立的儲存指令（`update_normalize_model_identity`），以避免與伺服器設定的儲存互相污染。
- **結構化通訊日誌**：`tracing` + `tracing-appender` 將結構化日誌寫入 `%APPDATA%\Poverello\Communication-Logs\proxy-*.log`。每個請求從 `AtomicU64` 計數器取得關聯 ID。日誌條目包含請求模型、閘道模型、上游模型、規範化結果與跳過原因。不記錄敏感資料（提示詞、主體、API 金鑰）。
- **PEAK 徽章**：儀表板中以粉紅色徽章標示峰值定價模型。
- **UTC 偏移顯示**：時區選擇器在每個選項旁顯示動態 UTC 偏移（如 UTC+09:00）。
- **Laguna S/XS 2.1 權杖上限失敗偵測**：在 SSE 串流與非串流回應中偵測 `stop_reason: "max_tokens"` 的僅推理回應。當達到每回合權杖上限而未產生可用文字或工具呼叫時記錄警告。適用於透過 OpenRouter 提供的所有 Poolside Laguna 模型。
- **Poolside thinking:disabled 傳遞**：將客戶端傳送的 `thinking: { type: "disabled" }` 轉換為 OpenRouter 的 `reasoning: { enabled: false }` 格式，用於 Poolside 模型，確保即使未儲存設定也能正確轉發停用的 thinking。
- **Laguna Opus 預設遷移**：一次性冪等遷移將 `poolside/laguna-s-2.1` OpenRouter 使用者的 `claude-opus-5` 預設從 thinking 開啟變更為普通模式。新安裝範本反映更新的預設值。
- **OpenRouter 多模型集**：每個使用者可擁有多個 OpenRouter 模型集，各有自己的 API 金鑰與模型設定。透過 Tauri 指令進行模型集的新增、讀取、更新、刪除。可從儀表板或設定切換活動模型集。模型集可透過拖曳重新排序、隱藏，並依設定的順序持久化。
- **OpenRouter 儀表板卡片**：儀表板為每個可見的 OpenRouter 模型集建立一張卡片，當沒有模型集時則提供備用卡片。模型摘要僅在 OpenRouter 顯示時隱藏第一個 `/` 之前的供應商命名空間；完整的上游 ID 在路由時保持不變。
- **OpenRouter 模型登錄**：內建的本機已知 OpenRouter 模型登錄（`model_capabilities.rs`、`builtinOpenRouter.ts`），含預先設定的能力（視覺、影片、thinking 策略、推理強度）、供應商分組與定價資料。用於無即時 API 呼叫的模型分類。
- **OpenRouter 定價詳情**：內建定價支援提示詞、輸出與快取輸入費率的目前值及調整後標準值，包括 GPT-5.6 Sol、Terra、Luna 與 Pro 變體。當兩者同時可用時，GUI 會一起顯示促銷與標準費率。
- **GPT-5.6 模型支援**：OpenRouter 模型集可使用 Sol、Terra 與 Luna 模型變體，並具備能力感知的 thinking 控制與長文本費率定價備註（如適用）。內建的 OpenAI GPT-5.6 Balanced 模型集為新安裝將 Opus 5 → GPT-5.6 Sol、Sonnet 5 → GPT-5.6 Terra、Haiku 4.5 → GPT-5.6 Luna 路由，三條路由皆以 Thinking High 推理強度；既有已儲存的路由不會自動變更。
- **儀表板驅動的視窗尺寸**：初始與列數變更時，依三欄網格中的可見儀表板卡片計算視窗高度。計算考量卡片高度、網格間距、原生最小尺寸、螢幕工作區、DPI 縮放與視窗裝飾，同時在列數不變時保留手動調整大小。
- **本地化 NSIS 安裝程式**：Windows 安裝程式提供英文、日文、簡體中文、繁體中文、韓文、法文、德文與西班牙文語言選擇，並內含 Poverello 應用程式圖示。
- **回歸測試涵蓋**：Vitest 涵蓋 OpenRouter 模型集排序與儲存競態、正式定價資料、儀表板卡片計數語意與螢幕感知視窗尺寸。
- **透過 OpenRouter 新增提供者**：InclusionAI 與 StepFun 新增為 OpenRouter 模型提供者，具備專用能力旗標、thinking 模式控制與供應商分組。
- **Tencent Hy3 thinking 模式**：支援 Tencent Hunyuan 模型的 Low/High 推理強度。proxy.rs 中的 thinking 模式轉換將 `thinking_mode` 對應到 OpenRouter 的 `reasoning` 格式。UI 以下拉選項顯示 Low/High。
- **Kimi K3 修正**：從能力定義中移除硬編碼的 `forced_reasoning_effort`。將固定的 "Max" 顯示替換為可設定的下拉選擇器。預設值取自已儲存的設定，若無則回退為 "max"。
- **設定寫入序列化**：所有寫入設定的 Tauri 指令皆透過 `execute_serialized_config_mutation` 搭配 `Mutex` 鎖進行序列化。`ConfigState` 結構提供 `applied_config`、`in_flight_config` 與 `pending_ops` 追蹤並附帶驗證。防止多個設定變更同時儲存時的競態條件。
- **OpenRouter UI 競態修正**：(1) `syncUiFromSavedRouteRef` 最新的 callback ref 防止過時的閉包覆寫新路由的 UI。(2) `rollbackRouteId` 守衛防止跨路由的 Phase 2 回滾。(3) `useRouteSaveGeneration` hook 為所有處理程式提供 `begin()`/`isCurrent()` 世代守衛。(4) 儲存佇列 hook（`useOpenRouterSaveQueue`）搭配清空迴圈、取代偵測與重新啟動 OR 彙總。
- **開發/穩定版應用程式識別隔離**：`paths.rs` 中的 `AppChannel` 列舉（`Stable`/`Dev`）選擇不同的識別碼（`com.soheidon.anthro-bridge` 對比 `.dev`）、設定目錄（`Poverello` 對比 `Poverello Dev`）與快取路徑。開發通道使用 `tauri.dev.conf.json`。NPM 腳本：`npm run dev`（開發）、`npm run dev:stable`（穩定）。
- **設定範本內嵌**：`include_str!()` 在編譯時期嵌入 `config_template.rs`，移除對內含 `config.json` 的執行期依賴。`merge_bundled_providers` 回傳帶型別錯誤處理的 `Result`。
- **前端回歸測試**：使用 `QueueHarness` 與 `GenerationHandlerHarness` 的 7 個 OpenRouter 儲存競態 Vitest 回歸測試。測試涵蓋：最新 callback ref、跨路由回滾守衛、識別擷取、重新整理重試（失敗與成功路徑）、進行中取代與世代守衛。
- **Claude Code 上下文管理**：針對 Claude Code 的模型感知自動壓縮。`resolve_effective_auto_compact` 將每條標準路由（claude-opus-5、claude-sonnet-5、claude-haiku-4-5）解析為其上游模型，在靜態 `model_catalog.json` 登錄中查詢每個模型的上下文容量，並在 Auto 模式下使用已知的最小容量作為安全上下文視窗。上下文控制僅在三種容量皆已知時套用（否則狀態為 Incomplete）。標題列切換可開啟/關閉上下文管理；進階模式與閾值在 `config.json` 的 `claude_code.auto_compact` 下設定。模式：`auto`、`manual`（`window_tokens`）、`claude_default`。
- **Claude Code 啟動命令產生**：`build_claude_code_launch_command` 產生完整的 PowerShell 命令，結合閘道連線變數（指向本機閘道的 `ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN` = `sk-local-gateway`）與 Claude Code 上下文控制變數（`CLAUDE_CODE_AUTO_COMPACT_WINDOW`、`CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`）。當上下文管理停用、不完整或設為 Claude 預設時，命令使用 `Remove-Item Env:... -ErrorAction SilentlyContinue` 移除過時的上下文變數，以避免先前設定的工作階段值洩漏到新的啟動中。Claude 設定面板中的「複製 Claude Code 啟動命令」按鈕會將命令複製到剪貼簿。Poverello 僅產生並複製命令——絕不會執行它。
- **共享模型路由模組**：`model_routing.rs` 將路由到上游的解析抽取為純函式，由 `proxy.rs` 與上下文解析器共享，確保上下文視窗解析出的上游模型與代理實際轉發的模型相同。
- **上下文容量登錄**：`model_catalog.json` 是已知上下文容量的靜態登錄，涵蓋內建的直接提供者模型（DeepSeek、MiniMax、Kimi、MiMo V2.6 與 V2.5）與內建的 OpenRouter 模型（Poolside、Tencent、InclusionAI、StepFun、OpenAI GPT-6.2、GPT-6.1、GPT-6、GPT Astra Latest、GPT-5.6 與 Google Gemini）。未知的自訂 OpenRouter 模型仍可作為有效的路由目標，但在加入元資料或設定手動模式之前，會將上下文管理回報為 Incomplete。
- **Google Gemini 模型支援**：OpenRouter 設定支援內建的 Gemini 3.1 Pro Preview 與 Gemini 3.7 Flash，並附有價格與能力資料。Gemini 3.7 Flash 會同時顯示促銷價格與刪除線標示的標準價格。
- **GLM（Z.ai）直接提供者支援**：使用設定的 `ZAI_API_KEY`（或 Poverello 儲存的金鑰）向 Z.ai 的 Anthropic 相容端點送出請求。Poverello 不判斷金鑰類型、Coding Plan 購買紀錄、帳戶允許名單或計費資格；使用前請參閱 [Z.ai 最新設定指南](https://zcode.z.ai/en/docs/configuration)。目錄包含 `glm-5.3`、`glm-5.3-flash`、`glm-5.3-flashx` 與 `glm-5.2`。GLM-5.3 系列一律啟用思考並可選推理強度（`low`、`high`、`max`）；GLM-5.2 提供一般/思考切換。空白或僅有思考內容的回應會在 Orchestrator 與 MCP 中以明確提供者錯誤 fail-closed。
- **v0.25.3 模型與 Thinking 安全控制**：新增 MiniMax M3.1 Flash、Kimi K3.1 Pro / Highspeed、GLM-5.3 直接模型，並區分 Kimi Code K3.1 ID。8 個 ID 僅支援 Thinking；停用要求在送往上游前拒絕。Kimi Code medium 轉為 high、xhigh 轉為 max。價格基準日期為 2026-10-31；Kimi K3.1 USD 為 CNY 參考換算，OpenRouter 執行時價格優先。
- **Antigravity Autocode 與 Skills & Rules（v0.25.4）**：External Review 與 Customize Coding Settings 位於頂部 Antigravity Autocode 分頁。以直接設定 Codex CLI 和 DeepSeek Harness 取代 Reviewer 預設組合；Codex 帳戶身分、驗證方式/狀態與設定 profile 分別處理，身分未知時不推測。Settings > Antigravity Skills & Rules 管理 Workflow Commands（含需確認並備份的修復）、CLI Tools、Task Presets、Global Rules 與 Nerf Skills。OpenRouter 新增 GPT-6.1 Terra 和 Terra Pro 的功能、推理與價格中繼資料。Reviewer Policy 使用 schema v3，預設值為 none（不使用外部審查器），支援 none、codex_only 與 codex_plus_deepseek；舊版 Reviewer 預設組合會被忽略。
- **Codex Autocode 與 Skills & Rules（v0.26.0）**：Codex Autocode 分頁用來設定 Codex Workflow Skills 的審查器。Settings > Codex Skills & Rules 管理三個 Codex 原生 Skill 與 CODEX_HOME/AGENTS.md 中由 Poverello 管理的區域。共用 Settings > CLI Tools 管理 Node.js/npm、Codex CLI、Gemini CLI 和 DeepSeek Harness。Gemini 預設關閉；啟用不會自動選取或啟動。
- **Windows CLI 程序處理（v0.26.1）**：非互動式 CLI 與 Node.js/npm 狀態檢查會隱藏主控台視窗，並在頁面導覽時共用具有效期限的記憶體快取。`0xC0000142` 等初始化錯誤會明確回報。使用者主動啟動的登入仍為互動式。此說明不表示已查明每個受影響環境中的歷史故障原因。
- **Codex 審查與診斷（v0.26.2）**：區分 Codex 目前工作階段中的工作與外部審查。優先審查器僅裁決有效判定之間的分歧，不能覆蓋失敗或未完成的審查，也不能忽略尚未解決的阻擋問題。DeepSeek 設定 overlay 無法證明作業系統強制隔離。提供 JSONL 診斷及附備份、確認流程的歷史 Skill 範本安全更新。
- **Anthropic 官方直接提供者**：透過 `ANTHROPIC_API_KEY` 直接連線 `https://api.anthropic.com`，不做協定轉換而轉送原生 Messages 請求；包含已驗證模型目錄、串流與非串流 token 上限故障診斷，以及原生取樣參數驗證。
- **多提供者閘道設定檔（`gateway_profile`）**：可為三個標準 Claude 路由（`claude-opus-5`、`claude-sonnet-5`、`claude-haiku-4-5`）分別指定提供者與模型。透過 `active_provider` 和 `active_gateway_profile_id` 啟用，設定存於 `gateway_profiles`，並整合能力檢查及 Claude Code 自動壓縮的上下文計算。
- **Poverello Skills 與 MCP 正式命名空間**：正式工具為 `poverello/plan`、`poverello/revise`、`poverello/review`，斜線命令為 `/pov-mcp-plan`、`/pov-mcp-revise`、`/pov-mcp-review`。Poverello 會在 Antigravity 中以新增方式註冊 `poverello` 伺服器鍵，同時保留 `anthro-bridge` 與舊 `/anthro-*` Skills 以維持相容性，並安全管理單一檔案生命週期。 除三個直接 MCP Skills 外，亦提供上層工作流程 Skills `/pov-full-cycle`、`/pov-plan-only` 與 `/pov-build-review`。
- **Orchestrator 正規化用量與成本引擎**：支援時會將 `input_tokens`、`output_tokens`、`raw_total_tokens`、`cache_read_tokens`、`cache_write_tokens` 寫入 RunJournal 與稽核記錄；缺少或無效的值維持未知，快取建立量序列化為 `cacheWriteTokens`。目前僅估算符合條件且快取桶明確為零的 Anthropic Direct Opus 5.5/Sonnet 5.5 Planner–Reviewer dispatch；其他情況為未定價，不代表零成本。金額以整數奈美元（`amount_nanos: u64`）計算並序列化為十進位字串，禁止浮點運算。嚴格核對費率表 ID、提供者、模型與幣別；未知或不符時 fail-closed 並標示未定價。`RunCostSummary` 狀態為 `Complete`、`Partial` 或 `Unavailable`；`list_journals()` 每次讀取都會依不可變 dispatch 紀錄重新彙總。
### GUI 管理工具

Tauri v2 + React 19 + TypeScript。頂層導覽包含 Gateway（儀表板）、MCP、Antigravity Autocode、Codex Autocode 與 Settings。Antigravity Autocode 包含 External Review 與 Nerf 編碼設定；Codex Autocode 用來設定 Codex Workflow Skills 的審查器。Settings 包含 General、CLI Tools、Claude Desktop、Antigravity MCP、Antigravity Skills & Rules 與 Codex Skills & Rules。Antigravity Skills & Rules 管理 Workflow Skills 與 Global Rules；舊指令 `/pov-nerf-balanced` 和 `/pov-nerf-lightweight` 已停用。Codex Skills & Rules 管理三個 Codex Workflow Skills 及 CODEX_HOME/AGENTS.md 中由 Poverello 管理的區域。Orchestrator 和 Auto-Converge 在一般導覽中維持隱藏；正式環境 dispatch 已停用，Stage 2 隔離尚未驗證。

```
+------------------------------------------+
|  Poverello                   |
|  [啟動/停止閘道] [狀態]        [=]     |
+------------------------------------------+
|  儀表板                                   |
|  +- 選擇 LLM 提供者 ------------------+|
|  | [DeepSeek] [MiMo] [MiniMax] [Kimi]  ||
|  +- 狀態 -------------------------------+
|  | 埠 4000 | API 金鑰 | 閘道 URL        ||
|  | 模型路由表                            ||
|  +- 最新日誌 ---------------------------+
|  | 日誌檢視器與 Pro/Flash 計數器         ||
|  +---------------------------------------+
+------------------------------------------+

設定 (=):
  +- 語言 -------------------------------+
  | 下拉選單即時切換                       |
  +- API 金鑰 ----------------------------+
  | 逐提供者 API 金鑰管理                  |
  +- Claude Desktop 設定 -----------------+
  | 設定 JSON 產生、複製、                  |
  | 設定檔偵測                             |
  +- 閘道設定 ----------------------------+
  | config.json 編輯器（進階）             |
  +---------------------------------------+
```

### Active Plan 與工作流程角色管理

- Antigravity Autocode 與 Codex Autocode 的 Active Plan 脈絡彼此獨立。每個介面固定顯示一個主要專案-計畫列，並可新增一個選用的第二列（最多兩列）。選取的 Markdown 檔會關聯至包含該檔案的 Git 儲存庫。移除第二列只會清除 Poverello 中的關聯，不會刪除專案或計畫檔。
- Workflow Skills 會讀取各介面的角色指派。必要角色缺漏、不受支援或無法使用時，工作流程會停止，不會暗中切換角色。角色指派本身不會啟動代理，也不會繞過審查安全閘門。
- 檢查點儲存在 Active Plan 中，記錄工作流程狀態、已完成工作、修改檔案、驗證結果、審查狀態與下一步操作。恢復前會驗證儲存庫身分、Active Plan 路徑、計畫 revision 與檔案身分、未解決問題及修改檔案狀態；任何不一致都會安全停止。
- Antigravity 與 Codex 分別儲存各自的專案-計畫列。獨立的計畫資料夾設定僅在沒有 Active Plan 時作為檔案選擇器的起始目錄；它不會限制檔案選取，也不定義實際的儲存庫根目錄。若所選計畫位於另一個 Git 儲存庫，會依所選檔案解析該儲存庫根目錄。
- 有 Active Plan 時，檔案選擇器會從該計畫所在資料夾開啟；否則使用已設定的起始資料夾；若未設定，則由系統原生檔案選擇器使用作業系統提供的預設資料夾，不會將應用程式工作目錄視為計畫根目錄。每列的計畫與儲存庫關聯依介面分別儲存。移除選用列不會修改關聯檔案。
- 路徑可直接編輯、透過資料夾選擇器指定或重設。無論選取儲存庫根目錄或其 `.plan` 資料夾，都會一致地正規化專案根目錄。

### Antigravity AgentOpt 與 Poverello 規則管理

- Antigravity 的兩個專案-計畫槽位各自保存獨立的 AgentOpt 目標資料夾、啟用/停用狀態與設定。預設情況下，每個槽位會跟隨其計畫中選取的專案；手動目標僅是該槽位的例外。
- FAST、BALANCED 和 STRICT 會立即套用各自管理的驗證值，並在儲存後重新讀取確認。Custom 會開啟詳細編輯器。其他已知與未知設定欄位都會保留。
- 可在 Settings > Antigravity Skills & Rules 中安裝或安全修復受管理的全域 `pov-direct.md` 規則。無法辨識或由使用者管理的內容會受到保護，不會被覆寫。

### OpenAI GPT-6.2 目錄與 Reviewer 支援

- OpenRouter 目錄包含 `openai/gpt-6.2-sol`、`openai/gpt-6.2-sol-pro`、`openai/gpt-6.2-astra` 和 `openai/gpt-6.2-astra-pro`，並提供各模型專屬的能力與推理中繼資料。Pro 版本使用獨立模型 ID。
- GPT-6.2 Sol 可作為 Codex CLI Reviewer。受支援的 Reviewer 模型只會顯示受支援的推理強度；已儲存的舊 `none` 值會遷移為 `low`，不會取代其他設定。

### 應用程式簽章更新

- 支援的 Windows 正式版使用 Tauri Updater 檢查 GitHub Releases，並從正式環境 `latest.json` 端點下載及安裝簽章更新。開發版會停用更新器。發布必須包含帶版本號的安裝程式、對應的 `.sig` 簽章和 `latest.json`；版本、簽章、資訊清單、標籤與資產都必須一致。草稿發布不會透過 `latest` 端點提供。

### Tencent Hy4 與 Antigravity Nerf 設定

- OpenRouter 精選目錄新增 `tencent/hy4`，支援 1,048,576-token context、圖片 URL/base64 輸入及 Thinking / High 推理設定。內建 `OpenRouter: Tencent` 設定檔預設將 Opus 路由至 Hy4；General 價格表顯示基準日為 2026-11-08 的參考快照。
- Nerf 設定在 Antigravity Autocode 管理。舊 `/pov-nerf-balanced` 與 `/pov-nerf-lightweight` 指令已停用。
- v0.27.0 未設定應用程式自動更新。自 v0.28.0 起，支援的 Windows 正式版使用 GitHub Releases 簽章更新；開發版仍停用更新器。

### Tauri 指令

| # | 指令 | 類型 | 說明 |
|---|------|------|------|
| 1 | `check_health` | async | 代理健康檢查 |
| 2 | `check_gateway_status` | sync | 埠 4000 + tokio 任務存活檢查 |
| 3 | `check_api_key` | sync | 活動提供者 API 金鑰狀態 |
| 4 | `set_env_api_key` | sync | 透過 setx 持久化 API 金鑰 |
| 5 | `get_port_4000_process` | sync | 透過 netstat 取得埠 4000 的 PID |
| 6 | `read_config` | sync | 讀取 config.json |
| 7 | `read_config_raw` | sync | 原始 config.json 文字 + 編碼偵測 |
| 8 | `write_config` | sync | 儲存 config.json (UTF-8 / Shift-JIS) |
| 9 | `read_latest_log` | sync | 讀取最新日誌 |
| 10 | `read_log` | sync | 讀取指定的日誌檔 |
| 11 | `list_logs` | sync | 列出日誌檔 |
| 12 | `create_new_log` | sync | 建立新日誌檔 |
| 13 | `open_logs_folder` | sync | 開啟日誌資料夾 |
| 14 | `open_path` | sync | 開啟任意路徑 |
| 15 | `find_claude_configs` | sync | 自動偵測 Claude Desktop 設定檔 |
| 16 | `start_proxy` | sync | 啟動代理（解析設定 -> 啟動 -> 驗證埠） |
| 17 | `stop_proxy` | sync | 停止代理（優雅關閉） |
| 18 | `proxy_status` | sync | 檢查任務存活狀態 |
| 19 | `check_all_api_keys` | sync | 所有提供者 API 金鑰狀態 |
| 20 | `update_active_provider` | sync | 儲存 active_provider |
| 21 | `update_provider_api_key_env` | sync | 儲存 provider api_key_env |
| 22 | `get_user_language` | sync | 取得已儲存的語言偏好設定 |
| 23 | `set_user_language` | sync | 儲存語言偏好設定 |
| 24 | `is_first_run` | sync | 判斷是否首次啟動（user_prefs.json 是否存在） |
| 25 | `openrouter_get_models` | async | 獲取/快取 OpenRouter 模型目錄 |
| 26 | `set_model_upstream` | sync | 儲存閘道模型的 upstream 模型 + thinking 設定 + 能力旗標 |
| 27 | `update_server_config` | sync | 儲存伺服器主機/埠/CORS 設定 |
| 28 | `update_normalize_model_identity` | sync | 儲存回應模型識別規範化切換（更新設定 + 執行期 AtomicBool） |
| 29 | `update_claude_code_auto_compact_global` | sync | 切換全域 Claude Code 上下文管理（啟用 + 觸發百分比） |
| 30 | `update_claude_code_auto_compact_target` | sync | 設定逐提供者/模型集的上下文模式（auto / manual / claude_default）+ 手動視窗權杖數 |
| 31 | `update_claude_code_context_settings` | sync | 全域 + 目標上下文設定的組合原子更新 |
| 32 | `resolve_claude_code_auto_compact` | sync | 解析有效的上下文設定（模式、視窗權杖數、觸發百分比、狀態） |
| 33 | `build_claude_code_launch_command` | sync | 產生完整的 PowerShell Claude Code 啟動命令（閘道 + 上下文環境變數） |
| 34 | `fetch_ollama_models` | async | Discover local models from loopback `GET http://127.0.0.1:11434/api/tags` (2s bounded timeout) |
| 35 | `get_claude_code_config` | sync | Read Claude Code routing, auto_compact, and third_party_provider settings |
| 36 | `update_claude_code_third_party` | sync | Save Ollama Local configuration (models, thinking_modes, context_windows, show_on_dashboard) |
| 37 | `set_claude_code_active_route` | sync | Set Claude Code active route (`gateway` or `ollama`) |
| 38 | `get_pov_direct_status` | sync | 讀取 Antigravity direct coding 規則狀態、雜湊與中繼資料 |
| 39 | `preview_pov_direct_content` | sync | 預覽產生的 `pov-direct.md` 內容及受管理區塊 |
| 40 | `apply_pov_direct_settings` | sync | 不可分割地儲存 direct coding 規則，包含備份、衝突偵測與已驗證復原 |
| 41 | `get_reviewer_policy` | sync | 讀取目前活動的 Reviewer Policy（`none / codex_only / codex_plus_deepseek`） |
| 42 | `set_reviewer_policy` | sync | 設定活動的 Reviewer Policy 並持久化至 `~/.gemini/antigravity-ide/pov-reviewer-policy.json` |
| 43 | `get_workflow_skills_policy_status` | sync | 讀取工作流程 Skills 的策略合規狀態及詳情 |
| 44 | `get_antigravity_global_rules_status` | sync | 檢查全域規則安裝狀態、雜湊相符及平台移除支援（`can_remove`） |
| 45 | `install_antigravity_global_rule` | sync | 安全安裝官方內建的標準全域規則範本（`codex-cli.md` 或 `deepseek-harness.md`） |
| 46 | `remove_antigravity_global_rule` | sync | 經 SHA-256 驗證安全移除已安裝的標準全域規則範本（僅限 Windows） |
| 47 | `install_all_antigravity_mcp_commands` | sync | 僅批次安裝 MCP 專屬的 3 個 MCP Skills（`/pov-mcp-plan`、`/pov-mcp-revise`、`/pov-mcp-review`） |

### 代理伺服器 (proxy.rs)

自 v0.3.0 起從 Python 移植到 Rust (axum 0.7/reqwest)。

#### 端點

| 方法 | 路徑 | 行為 |
|------|------|------|
| GET | `/health` | 健康檢查 |
| GET | `/v1/models` | 公開模型清單（僅 `visible: true`） |
| POST | `/v1/messages` | 模型解析 -> thinking 注入 -> 媒體檢查 -> 轉發（stream/non-stream） |
| POST | `/v1/messages/count_tokens` | 若支援則轉發至上游 |

#### 模型路由

使用每個提供者的 `models` 區段，從閘道模型 -> (提供者, 上游模型) 建立反向查詢表。由於所有提供者使用相同的閘道模型名稱，衝突時 `active_provider` 勝出。實際上，只有活動提供者的模型會進入路由表。

#### API 金鑰驗證（自 v0.5.0 起）

步驟 1：建立模型路由表（不需要 API 金鑰）
步驟 2：僅檢查路由表引用的提供者的 API 金鑰

#### Thinking 注入

對設定條目中 `thinking: "disabled"` 的模型，僅在使用者未明確設定 thinking 時注入 `{"type": "disabled"}`。

#### 回應模型規範化

當啟用 `normalize_response_model_identity` 時，代理會重寫上游回應中的 `model` 欄位：

- **非串流**：解析 JSON 回應，將 `model` 重寫為 Anthropic 標準名稱並重新序列化
- **串流 (SSE)**：攔截 `message_start` 事件幀，使用位元組範圍取代就地重寫 `model`，以保留 SSE 格式與空白字元
- **跳過原因**：`disabled`（切換關閉）、`non_success_status`（非 200 回應）、`content_encoding_not_transformable`（gzip/brotli）、`stream_error`、`stream_cancelled`
- **決策邏輯**：純函式（`should_normalize_nonstream`、`nonstream_skip_reason`）同時用於正式程式碼與測試

#### 媒體檢查 / 影像淨化

逐模型的 `supports_vision` / `supports_video` 旗標決定行為。對於接收影像的非視覺模型，套用 `non_vision_image_policy`：
- `replace`（預設）：將影像塊替換為佔位符文字
- `drop`：移除影像塊（若內容為空則插入佔位符）
- `reject`：返回 400 錯誤

視訊塊始終返回 400。`non_vision_image_policy` 可透過 `/health` 查看。

#### Claude Code 上下文管理

Claude Code 上下文控制使用兩個官方環境變數：

```
CLAUDE_CODE_AUTO_COMPACT_WINDOW
CLAUDE_AUTOCOMPACT_PCT_OVERRIDE
```

解析管線：

1. 將每條標準路由（claude-opus-5、claude-sonnet-5、claude-haiku-4-5）解析為其上游模型
2. 在 `model_catalog.json` 中查詢每個上游模型的上下文容量
3. 要求三種容量皆為已知
4. 使用已知的最小容量作為安全上下文視窗
5. 套用設定的觸發百分比

模式：`auto`（已知的最小容量）、`manual`（`window_tokens`）、`claude_default`（Claude Code 自己的預設；不設定任何變數）。有效狀態為 `applied`、`disabled` 或 `incomplete`。

啟動命令結合閘道連線變數與上下文變數：

```powershell
$env:ANTHROPIC_BASE_URL='http://127.0.0.1:4000'; $env:ANTHROPIC_AUTH_TOKEN='sk-local-gateway'; $env:CLAUDE_CODE_AUTO_COMPACT_WINDOW='262144'; $env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE='90'; claude
```

當未套用上下文控制時，命令會先移除過時的變數：

```powershell
Remove-Item Env:CLAUDE_CODE_AUTO_COMPACT_WINDOW -ErrorAction SilentlyContinue;
Remove-Item Env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE -ErrorAction SilentlyContinue;
```

百分比覆寫只會讓壓縮提前；會延遲壓縮超過 Claude Code 預設的值可能被忽略。Poverello 僅產生並複製命令——它絕不會執行命令，這也無法證明特定 Claude Code 版本會採用這些變數（最終確認需要 Claude Code 診斷或觀察到的壓縮行為）。

### 多語言

每語言一個檔案的架構，搭配 `import.meta.glob` 自動探索：

```
gui/src/i18n/lang/
  en.ts      英語（規範——定義 TranslationKey 類型）
  ja.ts      日語
  zh-CN.ts   中文（簡體）
  zh-TW.ts   中文（繁體）
  ko.ts      韓語
  fr.ts      法語
  de.ts      德語
  es.ts      西班牙語
```

要新增語言：複製 `en.ts`、翻譯、重新建置。不需要程式碼變更。

### config.json 參考

```json
{
  "active_provider": "deepseek",
  "providers": {
    "<provider_id>": {
      "display_name": "Display name",
      "upstream_url": "Anthropic-compatible API base URL",
      "api_key_env": "API key env var name",
      "default_model": "Fallback model name",
      "force_anthropic_version": null,
      "supports_count_tokens": false,
      "supports_vision": false,
      "supports_video": false,
      "model_map": { "claude-sonnet-4-5": "real-model-name" },
      "visible_models": ["claude-public-model-name"],
      "models": {
        "claude-sonnet-4-6": {
          "upstream_model": "real-model-name",
          "thinking_mode": "normal",
          "reasoning_effort": "high",
          "supports_vision": true,
          "supports_video": true,
          "visible": true
        }
      }
    },
    "openrouter": {
      "display_name": "OpenRouter",
      "upstream_url": "https://openrouter.ai/api/v1",
      "api_key_env": "OPENROUTER_API_KEY",
      "default_model": "openrouter/auto",
      "models": {
        "claude-opus-5": {
          "upstream_model": "poolside/laguna-s-2.1",
          "thinking_mode": "thinking",
          "reasoning_effort": "max",
          "supports_image_url": false,
          "supports_image_base64": false,
          "supports_video_url": false,
          "supports_video_base64": false
        },
        "claude-sonnet-5": {
          "upstream_model": "poolside/laguna-s-2.1",
          "thinking_mode": "normal",
          "supports_image_url": false,
          "supports_image_base64": false,
          "supports_video_url": false,
          "supports_video_base64": false
        },
        "claude-haiku-4-5": {
          "upstream_model": "poolside/laguna-xs-2.1",
          "thinking_mode": "thinking",
          "supports_image_url": false,
          "supports_image_base64": false,
          "supports_video_url": false,
          "supports_video_base64": false
        }
      }
    }
  },
  "non_vision_image_policy": "replace",
  "normalize_response_model_identity": true,
  "server": { "host": "127.0.0.1", "port": 4000, "enable_cors": false },
  "claude_code": {
    "auto_compact": {
      "enabled": false,
      "trigger_percent": 90
    }
  }
}
```

每個提供者或 OpenRouter 模型集也可以透過 `claude_code: { "auto_compact": { "mode": "auto" } }` 設定預設的上下文模式。路由的有效模式是提供者/模型集的值，若無則回退到全域區塊；`resolve_claude_code_auto_compact` 回傳解析後的結果。
