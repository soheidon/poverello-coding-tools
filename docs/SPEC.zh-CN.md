[English](../SPEC.md) | [日本語](SPEC.ja.md) | [中文(简体)](SPEC.zh-CN.md) | [中文(繁體)](SPEC.zh-TW.md) | [한국어](SPEC.ko.md) | [Français](SPEC.fr.md) | [Deutsch](SPEC.de.md) | [Español](SPEC.es.md)

# SPEC: Poverello Coding Tools

> **v0.26.0：** 新增 Codex Autocode、Codex Skills & Rules 和共享 CLI Tools。Gemini 默认关闭；在 Settings > CLI Tools 启用不会自动选择或启动审查。安装状态与认证状态分开。检测 Node.js/npm，但不会自动安装。Auto-Converge 仍隐藏，生产 dispatch 已禁用，Stage 2 隔离未验证。
> **v0.26.1：** 非交互式 CLI 和 Node.js/npm 状态检查不会打开控制台窗口，并会在切换标签页时复用短时缓存结果。Windows 的进程初始化错误（包括 `0xC0000142`）会明确报告；用户主动发起的登录仍使用交互式终端。
> **v0.26.2：** Codex Autocode 区分 Codex 在当前会话中的工作与外部审查器。优先审查器只裁定有效判定之间的分歧。DeepSeek Harness 的 headless 配置和工具限制不能证明 Windows 操作系统层面的文件系统或网络隔离。新增诊断日志和历史 Skill 模板的安全更新。
> **v0.27.0：** 新增按仓库选择 Active Plan、按界面分配 Planner / Reviser，以及在恢复前严格检查身份与未解决问题的检查点机制。新增 OpenRouter Tencent Hy4 模型与价格元数据；Antigravity Nerf 设置集中到 GUI，并停用旧斜杠命令。自动应用更新尚未启用。
> **v0.27.2：** 为 Antigravity Autocode 和 Codex Autocode 添加相互独立的计划文件夹位置设置。各位置会一致地用于计划操作；未配置时不会默默回退到应用程序的工作目录。还可直接选择现有 Markdown 计划文件并在编辑器中打开；界面显示活动计划的绝对路径和状态，文件选择器从该计划所在文件夹开始。
> **v0.27.3**: 为 Antigravity Autocode 和 Codex Autocode 添加相互独立的项目-计划行。每个界面始终保留一个主行，并可添加一个可选的第二行。选择 `.md` 计划文件后，会将其关联到包含该文件的 Git 仓库；两个界面分别保存各自的选择。计划文件夹设置仅在没有 Active Plan 时决定文件选择器的起始目录，不限制可选文件，也不定义项目根目录。移除可选行只会清除 Poverello 中的关联，不会删除文件。
> **v0.28.0**: 使 primary 与 secondary 项目计划槽位可平等选择，并为每个 Antigravity 项目添加独立的 AgentOpt 控制、FAST / BALANCED / STRICT 直接预设及自定义设置编辑器。可在设置中安装或修复受管理的 `pov-direct.md` 规则。将 GPT-6.2 Sol 加入 Codex CLI Reviewer，并将 GPT-6.2 Sol / Sol Pro / Astra / Astra Pro 加入 OpenRouter 目录。受支持的 Windows 正式版可通过 GitHub Releases 安装签名更新；开发版不使用更新器。

> **v0.28.7：** 将 Gateway API 设置模块化以便复用，新增经确认后在 Windows 上安装 Antigravity CLI 的流程，并通过最长 10 分钟的处理时限和 npm 日志位置提示提升 DeepSeek Harness CLI 安装与更新的可诊断性。

## 概述

一个薄型代理 + GUI 管理工具，可将 Claude Desktop / Claude Code 的 API 请求路由到多个提供商的 Anthropic 兼容端点。

### 架构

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

#### 设计原则

- **Claude Code 专用本地 LLM**：Claude Code CLI 可独立路由到本地 Ollama loopback 实例（`http://127.0.0.1:11434/v1`），无需 API 密钥。通过 `claude_code.active_route`（`gateway` 或 `ollama`）控制，并与 Claude Desktop 和 MCP 完全隔离。
- **外壳模型 + 提供商选择**: Claude Desktop 始终显示 `claude-opus-5` / `claude-sonnet-5` / `claude-haiku-4-5`。实际的 LLM 在 GUI 中选择（DeepSeek / MiniMax / Kimi / MiMo / OpenRouter）。活跃提供商的模型映射用于路由。
- **OpenRouter 支持**: 路由到 OpenRouter 的 Anthropic 兼容端点，默认使用 Poolside Laguna S/XS。专用 thinking 模式控制（Max/On/Off）在请求时转换为 OpenRouter 的 `reasoning` 格式。
- **仅活跃提供商需要 API 密钥**: 自 v0.5.0 起，启动时仅检查路由表引用的提供商的 API 密钥。非活跃提供商的密钥无需设置。
- **薄型代理**: 除 `model` 字段外不做任何修改。SSE 逐字节透传。
- **无损转发**: 消息正文、工具调用、thinking 块完全不加修改地透传。
- **Windows 原生 GUI**: Tauri v2 + React 19 + TypeScript。后端 Rust，前端 Vite + React 19。
- **零外部依赖**: 自 v0.3.0 起代理已嵌入 Tauri 二进制文件。无需 Python。
- **多语言**: 8 种语言（en, ja, zh-CN, zh-TW, ko, fr, de, es）。向 `lang/` 文件夹添加文件即可支持新语言。首次启动时显示语言选择器。
- **Direct DeepSeek 模型**：规范 API ID 为 `deepseek-flash` 和 `deepseek-v4-pro`；当前官方价格页面分别将其列为 DeepSeek-V4.1-Flash-1017 和 DeepSeek-V4-Pro-0813。两者支持 Anthropic Messages 兼容端点、工具调用、1M 上下文和最高 384K 输出 token。Flash 支持视觉输入，Pro 不支持。DeepSeek 仍接受旧 ID `deepseek-v4-flash` 和 `deepseek-v4-flash-vision-exp` 作为 Flash 别名；Poverello 内置默认值使用规范 ID。官方资料对 Pro 路由和计费的说明不一致；Poverello 显示公开费率，但无法核实单次请求的实际模型或费用。请参阅[价格页面](https://api-docs.deepseek.com/quick_start/pricing/)和[9 月 10 日公告](https://api-docs.deepseek.com/news/news260910/)。
- **能力检测**: 实时能力标志（supports_image_url, supports_image_base64, supports_video_url, supports_video_base64）从 OpenRouter API 获取并持久化到 config.json。
- **峰谷定价感知**: DeepSeek 和 OpenRouter 的峰值时段在本地时区显示。
- **DeepSeek 推理与价格日历**：Thinking 模式通过 `output_config.effort` 发送 Low / High / Max，Normal 模式关闭推理。工作日 UTC 01:00–04:00、06:00–10:00 为峰时（中国法定节假日除外）；周末和节假日全天为非峰时。Poverello 随附经核验的 2026 年中国节假日和调休工作日，并显示日历状态（`current` / `update_due` / `expired`）。未收录年份回退到常规星期/时段规则。DeepSeek 不计入 Orchestrator 成本估算。
- **MiniMax-M3 thinking 切换**: MiniMax-M3 通过 Anthropic 兼容 API 支持 Thinking ON/OFF（`thinking: {"type":"adaptive"}` / `{"type":"disabled"}`）。M2.x 系列模型仍为仅思考模式。启动时迁移将现有用户的旧 `thinking_only` 转换为 `thinking`。
- **小米 MiMo-V2.6 支持**: MiMo-V2.6-Flash、MiMo-V2.6-Pro 和 MiMo-V2.6-Pro-UltraSpeed 作为 Direct MiMo 提供商模型加入。三个模型均拥有 1,000,000 令牌上下文窗口及原生多模态支持（文本、图像、视频）。内置默认路由：Opus 5 → `mimo-v2.6-pro`（Thinking），Sonnet 5 → `mimo-v2.6-pro`（Normal），Haiku 4.5 → `mimo-v2.6-flash`（Thinking）。MiMo 仅支持 Normal/Thinking 切换——不支持推理强度级别（`supportsReasoningEffort: false`）。
- **MiMo V2.5 向后兼容**: 旧版 `mimo-v2.5`、`mimo-v2.5-pro` 和 `mimo-v2.5-pro-ultraspeed` 保留其原有能力并继续被静态识别。未修改的历史默认路由在启动时自动迁移至 V2.6；用户自定义的路由目标、thinking 模式和 default_model 设置均被保留。使用 `model_map` 但没有 `models` 对象的旧版配置，将通过静态能力解析器（`try_resolve_static_model_capabilities`）逐路由解析能力，而非回退到提供商级别的标志，从而确保 V2.6 路由即使在旧版配置中也能获得正确的视频能力。
- **响应模型标识规范化**: 将 API 响应（SSE 流式和非流式）中的上游模型名称重写回 Anthropic 官方模型名称。由 config.json 中的 `normalize_response_model_identity` 和运行时 `AtomicBool` 控制。独立的保存命令（`update_normalize_model_identity`）以避免与服务器配置保存相互污染。
- **结构化通信日志**: `tracing` + `tracing-appender` 将结构化日志写入 `%APPDATA%\Poverello\Communication-Logs\proxy-*.log`。每个请求通过 `AtomicU64` 计数器获得关联 ID。日志条目包含请求模型、网关模型、上游模型、规范化结果和跳过原因。不记录任何敏感数据（提示词、正文、API 密钥）。
- **PEAK 徽章**: 仪表板中为峰值价格模型显示彩色粉色徽章。
- **UTC 偏移显示**: 时区选择器在每个选项旁显示动态 UTC 偏移（如 UTC+09:00）。
- **Laguna S/XS 2.1 令牌上限失败检测**: 在 SSE 流和非流响应中检测带有 `stop_reason: "max_tokens"` 的纯推理响应。当达到每轮令牌上限而未产生可用文本或工具调用时记录警告。适用于通过 OpenRouter 使用的所有 Poolside Laguna 模型。
- **Poolside thinking:disabled 透传**: 将客户端发送的 `thinking: { type: "disabled" }` 转换为 OpenRouter 的 `reasoning: { enabled: false }` 格式以用于 Poolside 模型，确保即使未保存配置设置也能正确转发禁用的 thinking。
- **Laguna Opus 默认迁移**: 一次性幂等迁移将 `poolside/laguna-s-2.1` OpenRouter 用户的 `claude-opus-5` 默认值从 thinking 开启改为普通模式。新安装模板反映更新后的默认值。
- **OpenRouter 多模型集**: 每个用户可有多个 OpenRouter 模型集，每个模型集有自己的 API 密钥和模型配置。通过 Tauri 命令进行模型集的增删改查（CRUD）。可从仪表板或设置切换活跃模型集。模型集可通过拖拽重新排序、隐藏，并按配置的顺序持久化。
- **OpenRouter 仪表板卡片**: 仪表板为每个可见的 OpenRouter 模型集创建一个卡片，模型集不存在时显示回退卡片。模型摘要仅在 OpenRouter 显示时隐藏第一个 `/` 之前的供应商命名空间；完整的上游 ID 保持不变以用于路由。
- **OpenRouter 模型注册表**: 内置的已知 OpenRouter 模型注册表（`model_capabilities.rs`、`builtinOpenRouter.ts`），带有预配置的能力（视觉、视频、thinking 策略、推理强度）、供应商分组和价格数据。用于无需实时 API 调用即可进行模型分类。
- **OpenRouter 价格详情**: 内置价格支持当前值和修订后的标准值，涵盖提示词、输出和缓存输入费率，包括 GPT-5.6 Sol、Terra、Luna 和 Pro 变体。GUI 在两者同时可用时同时显示促销价和标准价。
- **GPT-5.6 模型支持**: OpenRouter 模型集可使用 Sol、Terra 和 Luna 模型变体，具有能力感知的 thinking 控制以及适用的长上下文费率价格说明。内置的 OpenAI GPT-5.6 Balanced 模型集将 Opus 5 → GPT-5.6 Sol、Sonnet 5 → GPT-5.6 Terra、Haiku 4.5 → GPT-5.6 Luna 进行路由，三条路由均采用 Thinking High 推理强度（适用于新安装）；已保存的路由不会自动更改。
- **仪表板驱动的窗口尺寸**: 初始及行数变化时，根据三列网格中可见的仪表板卡片计算窗口高度。计算会考虑卡片高度、网格间距、原生最小尺寸、监视器工作区、DPI 缩放和窗口装饰，同时在行数不变时保留手动调整大小。
- **本地化 NSIS 安装程序**: Windows 安装程序提供英语、日语、简体中文、繁体中文、韩语、法语、德语和西班牙语语言选项，并捆绑 Poverello 应用图标。
- **回归测试覆盖**: Vitest 覆盖包括 OpenRouter 模型集排序和保存竞争、生产价格数据、仪表板卡片数量语义和监视器感知的窗口尺寸。
- **通过 OpenRouter 新增提供商**: InclusionAI 和 StepFun 作为 OpenRouter 模型提供商加入，具有专用能力标志、thinking 模式控制和供应商分组。
- **Tencent Hy3 thinking 模式**: 支持腾讯混元（Hunyuan）模型的 Low/High 推理强度。proxy.rs 中的 thinking 模式转换将 `thinking_mode` 映射为 OpenRouter 的 `reasoning` 格式。UI 将 Low/High 显示为下拉选项。
- **Kimi K3 修复**: 从能力定义中移除了硬编码的 `forced_reasoning_effort`。将固定的 "Max" 显示替换为可配置的下拉选择器。默认值来自已保存的配置，回退到 "max"。
- **配置写入序列化**: 所有写入配置的 Tauri 命令都通过 `execute_serialized_config_mutation` 配合 `Mutex` 守卫进行序列化。`ConfigState` 结构体提供 `applied_config`、`in_flight_config` 和 `pending_ops` 跟踪及验证。防止多个设置更改同时保存时出现竞争条件。
- **OpenRouter UI 竞争修复**: (1) `syncUiFromSavedRouteRef` 最新回调 ref 防止陈旧闭包覆盖新路由的 UI。(2) `rollbackRouteId` 守卫防止跨路由的 Phase 2 回滚。(3) `useRouteSaveGeneration` hook 为所有处理器提供 `begin()`/`isCurrent()` 代际守卫。(4) 保存队列 hook（`useOpenRouterSaveQueue`）具有排空循环、抢占检测和 OpenRouter 聚合重启。
- **开发/正式版应用标识隔离**: `paths.rs` 中的 `AppChannel` 枚举（`Stable`/`Dev`）选择不同的标识符（`com.soheidon.anthro-bridge` vs `.dev`）、配置目录（`Poverello` vs `Poverello Dev`）和缓存路径。开发通道使用 `tauri.dev.conf.json`。NPM 脚本：`npm run dev`（开发）、`npm run dev:stable`（正式版）。
- **配置模板嵌入**: `include_str!()` 在编译时嵌入 `config_template.rs`，消除了对捆绑的 `config.json` 的运行时依赖。`merge_bundled_providers` 返回带类型化错误处理的 `Result`。
- **前端回归测试**: 7 个针对 OpenRouter 保存竞争条件的 vitest 回归测试，使用 `QueueHarness` 和 `GenerationHandlerHarness`。测试覆盖：最新回调 ref、跨路由回滚守卫、身份捕获、刷新重试（失败 + 成功路径）、进行中的抢占和代际守卫。
- **Claude Code 上下文管理**: 针对 Claude Code 的模型感知自动压缩。`resolve_effective_auto_compact` 将每条标准路由（claude-opus-5、claude-sonnet-5、claude-haiku-4-5）解析为其上游模型，在静态的 `model_catalog.json` 注册表中查找每个模型的上下文容量，在 Auto 模式下使用最小已知容量作为安全上下文窗口。上下文控制仅在所有三个容量都已知时应用（否则状态为 Incomplete）。标题栏切换开关可开启/关闭上下文管理；高级模式和阈值在 `config.json` 的 `claude_code.auto_compact` 下设置。模式：`auto`、`manual`（`window_tokens`）、`claude_default`。
- **Claude Code 启动命令生成**: `build_claude_code_launch_command` 生成一条完整的 PowerShell 命令，结合网关连接变量（`ANTHROPIC_BASE_URL` 指向本地网关，`ANTHROPIC_AUTH_TOKEN` = `sk-local-gateway`）与 Claude Code 上下文控制变量（`CLAUDE_CODE_AUTO_COMPACT_WINDOW`、`CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`）。当上下文管理被禁用、不完整或设置为 Claude 默认值时，该命令使用 `Remove-Item Env:... -ErrorAction SilentlyContinue` 移除过期的上下文变量，以避免先前设置的会话值泄漏到新的启动中。Claude 设置面板中的"复制 Claude Code 启动命令"按钮将命令复制到剪贴板。Poverello 仅生成并复制该命令——它从不执行该命令。
- **共享模型路由模块**: `model_routing.rs` 将路由到上游的解析提取为纯函数，由 `proxy.rs` 和上下文解析器共享，确保上下文窗口解析出的上游模型与代理实际转发的模型一致。
- **上下文容量注册表**: `model_catalog.json` 是已知上下文容量的静态注册表，涵盖内置直连提供商模型（DeepSeek、MiniMax、Kimi、MiMo V2.6 和 V2.5）和内置 OpenRouter 模型（Poolside、Tencent、InclusionAI、StepFun、OpenAI GPT-6.2、GPT-6.1、GPT-6、GPT Astra Latest、GPT-5.6 和 Google Gemini）。未知的自定义 OpenRouter 模型仍是有效的路由目标，但会报告上下文管理为 Incomplete，直到添加元数据或配置手动模式。
- **Google Gemini 模型支持**：OpenRouter 配置支持内置的 Gemini 3.1 Pro Preview 和 Gemini 3.7 Flash，并提供价格与能力数据。Gemini 3.7 Flash 同时显示促销价和带删除线的常规价格。
- **GLM（Z.ai）直连提供商支持**：使用配置的 `ZAI_API_KEY`（或 Poverello 中保存的密钥）向 Z.ai 的 Anthropic 兼容端点发送请求。Poverello 不判断密钥类型、Coding Plan 购买记录、账户白名单或计费资格；使用前请查看 [Z.ai 当前配置指南](https://zcode.z.ai/en/docs/configuration)。目录包含 `glm-5.3`、`glm-5.3-flash`、`glm-5.3-flashx` 和 `glm-5.2`。GLM-5.3 系列始终启用思考并可选推理强度（`low`、`high`、`max`）；GLM-5.2 提供普通/思考切换。空响应或仅含思考内容的响应会在 Orchestrator 与 MCP 中以明确的提供商错误 fail-closed。
- **v0.25.3 模型与 Thinking 安全控制**：新增 MiniMax M3.1 Flash、Kimi K3.1 Pro / Highspeed、GLM-5.3 直连模型，并区分 Kimi Code K3.1 ID。8 个 ID 仅支持 Thinking；禁用请求在发送上游前拒绝。Kimi Code medium 转为 high、xhigh 转为 max。价格基准日期为 2026-10-31；Kimi K3.1 USD 为 CNY 参考换算，OpenRouter 运行时价格优先。
- **Antigravity Autocode 与 Skills & Rules（v0.25.4）**：External Review 和 Customize Coding Settings 位于顶部 Antigravity Autocode 标签页。以直接配置 Codex CLI 和 DeepSeek Harness 取代 Reviewer 预设；Codex 账户身份、认证方式/状态和配置 profile 分别处理，身份未知时不作推断。Settings > Antigravity Skills & Rules 管理 Workflow Commands（含需确认并备份的修复）、CLI Tools、Task Presets、Global Rules 和 Nerf Skills。OpenRouter 新增 GPT-6.1 Terra 和 Terra Pro 的能力、推理及价格元数据。Reviewer Policy 使用 schema v3，默认值为 none（不使用外部审查器），支持 none、codex_only 和 codex_plus_deepseek；旧版 Reviewer 预设会被忽略。
- **Codex Autocode 与 Skills & Rules（v0.26.0）**：Codex Autocode 标签页用于配置 Codex Workflow Skills 的审查器。Settings > Codex Skills & Rules 管理三个 Codex 原生 Skill 和 CODEX_HOME/AGENTS.md 中由 Poverello 管理的区域。共享 Settings > CLI Tools 管理 Node.js/npm、Codex CLI、Gemini CLI 和 DeepSeek Harness。Gemini 默认关闭；启用不会自动选择或启动。
- **Windows CLI 进程处理（v0.26.1）**：非交互式 CLI 和 Node.js/npm 状态检查会隐藏控制台窗口，并在页面导航时共享有期限的内存缓存。`0xC0000142` 等初始化错误会明确报告。用户主动启动的登录仍保持交互式。此说明不代表已查明每个受影响环境中的历史故障原因。
- **Codex 审查与诊断（v0.26.2）**：区分 Codex 当前会话中的工作与外部审查。优先审查器仅裁定有效判定之间的分歧，不能覆盖失败或未完成的审查，也不能忽略尚未解决的阻断问题。DeepSeek 配置 overlay 不能证明操作系统强制隔离。提供 JSONL 诊断及带备份、确认的历史 Skill 模板安全更新。
- **Anthropic 官方直连提供商**：通过 `ANTHROPIC_API_KEY` 直连 `https://api.anthropic.com`，不经协议转换转发原生 Messages 请求；包括已验证模型目录、流式和非流式 token 上限故障诊断，以及原生采样参数验证。
- **多提供商网关配置（`gateway_profile`）**：可为三个标准 Claude 路由（`claude-opus-5`、`claude-sonnet-5`、`claude-haiku-4-5`）分别指定提供商和模型。由 `active_provider` 与 `active_gateway_profile_id` 激活，配置存放于 `gateway_profiles`，并集成能力检查及 Claude Code 自动压缩的上下文计算。
- **Poverello Skills 与 MCP 正式命名空间**：正式工具为 `poverello/plan`、`poverello/revise`、`poverello/review`，斜杠命令为 `/pov-mcp-plan`、`/pov-mcp-revise`、`/pov-mcp-review`。Poverello 会在 Antigravity 中增量注册 `poverello` 服务键，同时保留 `anthro-bridge` 和旧 `/anthro-*` Skills 以保持兼容，并安全管理单文件生命周期。 除三个直接 MCP Skills 外，还提供上层工作流 Skills `/pov-full-cycle`、`/pov-plan-only` 和 `/pov-build-review`。
- **Orchestrator 规范化用量与成本引擎**：支持时将 `input_tokens`、`output_tokens`、`raw_total_tokens`、`cache_read_tokens`、`cache_write_tokens` 写入 RunJournal 和审计记录；缺失或无效值保持未知，缓存创建量序列化为 `cacheWriteTokens`。目前仅估算符合条件且缓存分桶明确为零的 Anthropic Direct Opus 5.5/Sonnet 5.5 Planner–Reviewer dispatch；其他情况是未定价，不代表零成本。金额以整数纳美元（`amount_nanos: u64`）计算并序列化为十进制字符串，禁止浮点运算。严格核对价格表 ID、提供商、模型和币种；未知或不匹配时 fail-closed 并标记未定价。`RunCostSummary` 状态为 `Complete`、`Partial` 或 `Unavailable`；`list_journals()` 每次读取都会根据不可变 dispatch 记录重新聚合。
### GUI 管理工具

Tauri v2 + React 19 + TypeScript。顶层导航包含 Gateway（仪表板）、MCP、Antigravity Autocode、Codex Autocode 和 Settings。Antigravity Autocode 包含 External Review 和 Nerf 编码设置；Codex Autocode 用于配置 Codex Workflow Skills 的审查器。Settings 包含 General、CLI Tools、Claude Desktop、Antigravity MCP、Antigravity Skills & Rules 和 Codex Skills & Rules。Antigravity Skills & Rules 管理 Workflow Skills 和 Global Rules；旧命令 `/pov-nerf-balanced` 与 `/pov-nerf-lightweight` 已停用。Codex Skills & Rules 管理三个 Codex Workflow Skills 及 CODEX_HOME/AGENTS.md 中由 Poverello 管理的区域。Orchestrator 和 Auto-Converge 在常规导航中保持隐藏；生产 dispatch 已禁用，Stage 2 隔离尚未验证。

```
+------------------------------------------+
|  Poverello                   |
|  [启动/停止网关] [状态]    [=]   |
+------------------------------------------+
|  仪表板                                   |
|  +- 选择 LLM 提供商 -------------------+|
|  | [DeepSeek] [MiMo] [MiniMax] [Kimi]          ||
|  +- 状态 -------------------------------+
|  | 端口 4000 | API 密钥 | 网关 URL     ||
|  | 模型路由表                            ||
|  +- 最新日志 ----------------------------+
|  | 带 Pro/Flash 计数器的日志查看器      ||
|  +---------------------------------------+
+------------------------------------------+

设置 (=):
  +- 语言 --------------------------------+
  | 下拉菜单即时切换                      |
  +- API 密钥 ----------------------------+
  | 按提供商管理 API 密钥                 |
  +- Claude Desktop 设置 -----------------+
  | 配置 JSON 生成、复制、                 |
  | 配置文件检测                          |
  +- 网关配置 ----------------------------+
  | config.json 编辑器（高级）            |
  +---------------------------------------+
```

### Active Plan 与工作流角色管理

- Antigravity Autocode 与 Codex Autocode 的 Active Plan 上下文彼此独立。每个界面始终有一个主项目-计划行，并可添加一个可选的第二行（最多两行）。选中的 Markdown 文件会关联到包含该文件的 Git 仓库。移除第二行只会清除 Poverello 中的关联，不会删除项目或计划文件。
- Workflow Skills 会读取各界面的角色分配。必要角色缺失、不受支持或不可用时，工作流会停止，不会隐式切换角色。角色分配本身不会启动代理，也不会绕过审查安全门。
- 检查点保存在 Active Plan 中，记录工作流状态、已完成工作、修改文件、验证结果、审查状态和下一步操作。恢复前会验证仓库身份、Active Plan 路径、计划 revision 与文件身份、未解决问题及修改文件状态；任何不匹配都会安全停止。
- Antigravity 和 Codex 分别保存各自的项目-计划行。单独的计划文件夹设置仅在没有 Active Plan 时用作文件选择器的起始目录；它不会限制文件选择，也不定义实际的仓库根目录。如果所选计划位于另一个 Git 仓库，会根据所选文件解析该仓库根目录。
- 有 Active Plan 时，文件选择器从该计划所在文件夹打开；否则使用已配置的起始目录；若未配置，则由系统原生文件选择器使用操作系统提供的默认目录，不会将应用程序工作目录视为计划根目录。每行的计划和仓库关联按界面分别保存。移除可选行不会修改关联文件。
- 路径支持直接编辑、通过文件夹选择器指定或重置。无论选择仓库根目录还是其 `.plan` 文件夹，都会统一规范化项目根路径。

### Antigravity AgentOpt 与 Poverello 规则管理

- Antigravity 的两个项目-计划槽位分别保存独立的 AgentOpt 目标目录、启用/禁用状态和配置。默认情况下，每个槽位跟随其计划中选择的项目；手动目标仅作为该槽位的例外。
- FAST、BALANCED 和 STRICT 会立即应用各自管理的验证值，并在保存后重新读取验证。Custom 会打开详细编辑器。其他已知和未知配置字段都会保留。
- 可在 Settings > Antigravity Skills & Rules 中安装或安全修复受管理的全局 `pov-direct.md` 规则。无法识别或由用户管理的内容会受到保护，不会被覆盖。

### OpenAI GPT-6.2 目录与 Reviewer 支持

- OpenRouter 目录包含 `openai/gpt-6.2-sol`、`openai/gpt-6.2-sol-pro`、`openai/gpt-6.2-astra` 和 `openai/gpt-6.2-astra-pro`，并提供各模型对应的能力与推理元数据。Pro 版本使用独立模型 ID。
- GPT-6.2 Sol 可用作 Codex CLI Reviewer。受支持的 Reviewer 模型仅显示受支持的推理强度；已保存的旧 `none` 值会迁移为 `low`，且不会替换其他设置。

### 应用签名更新

- 受支持的 Windows 正式版使用 Tauri Updater 检查 GitHub Releases，并从生产 `latest.json` 端点下载和安装签名更新。开发版禁用更新器。发布必须包含带版本号的安装程序、对应的 `.sig` 签名和 `latest.json`；版本、签名、清单、标签和资源必须一致。草稿发布不会通过 `latest` 端点提供。

### Tencent Hy4 与 Antigravity Nerf 设置

- OpenRouter 精选目录加入 `tencent/hy4`，支持 1,048,576-token 上下文、图片 URL/base64 输入及 Thinking / High 推理设置。内置 `OpenRouter: Tencent` 配置默认将 Opus 路由到 Hy4；General 价格表显示基准日为 2026-11-08 的参考快照。
- Nerf 设置在 Antigravity Autocode 中管理。旧 `/pov-nerf-balanced` 和 `/pov-nerf-lightweight` 命令已停用。
- v0.27.0 未配置自动应用更新。自 v0.28.0 起，受支持的 Windows 正式版使用 GitHub Releases 签名更新；开发版仍禁用更新器。

### Tauri 命令

| # | 命令名 | 类型 | 说明 |
|---|--------|------|------|
| 1 | `check_health` | async | 代理健康检查 |
| 2 | `check_gateway_status` | sync | 端口 4000 + tokio 任务存活检查 |
| 3 | `check_api_key` | sync | 活跃提供商 API 密钥状态 |
| 4 | `set_env_api_key` | sync | 通过 setx 持久保存 API 密钥 |
| 5 | `get_port_4000_process` | sync | 通过 netstat 获取端口 4000 的 PID |
| 6 | `read_config` | sync | 读取 config.json |
| 7 | `read_config_raw` | sync | config.json 原始文本 + 编码检测 |
| 8 | `write_config` | sync | 保存 config.json（UTF-8 / Shift-JIS） |
| 9 | `read_latest_log` | sync | 读取最新日志 |
| 10 | `read_log` | sync | 读取指定日志文件 |
| 11 | `list_logs` | sync | 日志文件列表 |
| 12 | `create_new_log` | sync | 创建新日志文件 |
| 13 | `open_logs_folder` | sync | 打开日志文件夹 |
| 14 | `open_path` | sync | 打开任意路径 |
| 15 | `find_claude_configs` | sync | 自动检测 Claude Desktop 配置文件 |
| 16 | `start_proxy` | sync | 启动代理（解析配置 -> 生成 -> 验证端口） |
| 17 | `stop_proxy` | sync | 停止代理（优雅关闭） |
| 18 | `proxy_status` | sync | 检查任务存活 |
| 19 | `check_all_api_keys` | sync | 所有提供商的 API 密钥状态 |
| 20 | `update_active_provider` | sync | 保存 active_provider |
| 21 | `update_provider_api_key_env` | sync | 保存提供商 api_key_env |
| 22 | `get_user_language` | sync | 获取已保存的语言偏好 |
| 23 | `set_user_language` | sync | 保存语言偏好 |
| 24 | `is_first_run` | sync | 判定首次运行（user_prefs.json 是否存在） |
| 25 | `openrouter_get_models` | async | 获取/缓存 OpenRouter 模型目录 |
| 26 | `set_model_upstream` | sync | 保存网关模型的上游模型 + thinking 配置 + 能力标志 |
| 27 | `update_server_config` | sync | 保存服务器 host/port/CORS 设置 |
| 28 | `update_normalize_model_identity` | sync | 保存响应模型标识规范化开关（更新配置 + 运行时 AtomicBool） |
| 29 | `update_claude_code_auto_compact_global` | sync | 切换全局 Claude Code 上下文管理（enabled + trigger percent） |
| 30 | `update_claude_code_auto_compact_target` | sync | 设置每提供商/模型集的上下文模式（auto / manual / claude_default）+ 手动 window tokens |
| 31 | `update_claude_code_context_settings` | sync | 全局 + 目标上下文设置的组合原子更新 |
| 32 | `resolve_claude_code_auto_compact` | sync | 解析有效上下文设置（模式、window tokens、trigger percent、状态） |
| 33 | `build_claude_code_launch_command` | sync | 生成完整的 PowerShell Claude Code 启动命令（网关 + 上下文环境变量） |
| 34 | `fetch_ollama_models` | async | Discover local models from loopback `GET http://127.0.0.1:11434/api/tags` (2s bounded timeout) |
| 35 | `get_claude_code_config` | sync | Read Claude Code routing, auto_compact, and third_party_provider settings |
| 36 | `update_claude_code_third_party` | sync | Save Ollama Local configuration (models, thinking_modes, context_windows, show_on_dashboard) |
| 37 | `set_claude_code_active_route` | sync | Set Claude Code active route (`gateway` or `ollama`) |
| 38 | `get_pov_direct_status` | sync | 读取 Antigravity direct coding 规则状态、哈希与元数据 |
| 39 | `preview_pov_direct_content` | sync | 预览生成的 `pov-direct.md` 内容及受管理区块 |
| 40 | `apply_pov_direct_settings` | sync | 原子化保存 direct coding 规则，包含备份、冲突检测与已验证回滚 |
| 41 | `get_reviewer_policy` | sync | 读取当前活动的 Reviewer Policy（`none / codex_only / codex_plus_deepseek`） |
| 42 | `set_reviewer_policy` | sync | 设置活动的 Reviewer Policy 并持久化至 `~/.gemini/antigravity-ide/pov-reviewer-policy.json` |
| 43 | `get_workflow_skills_policy_status` | sync | 读取工作流 Skills 的策略合规状态及详情 |
| 44 | `get_antigravity_global_rules_status` | sync | 检查全局规则安装状态、哈希匹配及平台移除支持（`can_remove`） |
| 45 | `install_antigravity_global_rule` | sync | 安全安装官方内置的标准全局规则模板（`codex-cli.md` 或 `deepseek-harness.md`） |
| 46 | `remove_antigravity_global_rule` | sync | 经 SHA-256 校验安全移除已安装的标准全局规则模板（仅限 Windows） |
| 47 | `install_all_antigravity_mcp_commands` | sync | 仅批量安装 MCP 专属的 3 个 MCP Skills（`/pov-mcp-plan`、`/pov-mcp-revise`、`/pov-mcp-review`） |

### 代理服务器 (proxy.rs)

v0.3.0 中从 Python 移植到 Rust (axum 0.7/reqwest)。

#### 端点

| 方法 | 路径 | 行为 |
|--------|------|------|
| GET | `/health` | 健康检查 |
| GET | `/v1/models` | 公开模型列表（仅 `visible: true`） |
| POST | `/v1/messages` | 模型解析 -> thinking 注入 -> 媒体检查 -> 转发（stream/non-stream） |
| POST | `/v1/messages/count_tokens` | 如果支持则转发到上游 |

#### 模型路由

使用各提供商的 `models` 部分构建 gateway model -> (provider, upstream model) 反向查找表。由于所有提供商使用相同的网关模型名称，冲突时 `active_provider` 优先。实际上，只有活跃提供商的模型会进入路由表。

#### API 密钥验证（自 v0.5.0）

第 1 步: 构建模型路由表（无需 API 密钥）
第 2 步: 仅检查路由表引用的提供商的 API 密钥

#### Thinking 注入

对于配置条目中 `thinking: "disabled"` 的模型，仅当用户未显式设置 thinking 时注入 `{"type": "disabled"}`。

#### 响应模型规范化

当启用 `normalize_response_model_identity` 时，代理会重写上游响应中的 `model` 字段：

- **非流式**: 解析 JSON 响应，将 `model` 重写为 Anthropic 规范名称，重新序列化
- **流式（SSE）**: 拦截 `message_start` 事件帧，使用字节范围替换就地重写 `model`，以保留 SSE 格式和空白
- **跳过原因**: `disabled`（开关关闭）、`non_success_status`（非 200 响应）、`content_encoding_not_transformable`（gzip/brotli）、`stream_error`、`stream_cancelled`
- **决策逻辑**: 纯函数（`should_normalize_nonstream`、`nonstream_skip_reason`），生产代码和测试共用

#### 媒体检查 / 图像清理

按模型的 `supports_vision` / `supports_video` 标志判断行为。对于收到图像但不支持视觉的模型，适用 `non_vision_image_policy`：
- `replace`（默认）: 将图像块替换为占位符文本
- `drop`: 删除图像块（内容为空时插入占位符）
- `reject`: 返回 400 错误

视频块始终返回 400。`non_vision_image_policy` 可通过 `/health` 查看。

#### Claude Code 上下文管理

Claude Code 上下文控制使用两个官方环境变量：

```
CLAUDE_CODE_AUTO_COMPACT_WINDOW
CLAUDE_AUTOCOMPACT_PCT_OVERRIDE
```

解析管线：

1. 将每条标准路由（claude-opus-5、claude-sonnet-5、claude-haiku-4-5）解析为其上游模型
2. 在 `model_catalog.json` 中查找每个上游模型的上下文容量
3. 要求三个容量全部已知
4. 使用最小已知容量作为安全上下文窗口
5. 应用配置的触发百分比

模式：`auto`（最小已知容量）、`manual`（`window_tokens`）、`claude_default`（Claude Code 自身的默认值；不设置变量）。有效状态为 `applied`、`disabled` 或 `incomplete`。

启动命令结合网关连接变量与上下文变量：

```powershell
$env:ANTHROPIC_BASE_URL='http://127.0.0.1:4000'; $env:ANTHROPIC_AUTH_TOKEN='sk-local-gateway'; $env:CLAUDE_CODE_AUTO_COMPACT_WINDOW='262144'; $env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE='90'; claude
```

当上下文控制未应用时，命令会先移除过期的变量：

```powershell
Remove-Item Env:CLAUDE_CODE_AUTO_COMPACT_WINDOW -ErrorAction SilentlyContinue;
Remove-Item Env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE -ErrorAction SilentlyContinue;
```

百分比覆盖只会提前触发压缩；延迟压缩超过 Claude Code 默认值的值可能被忽略。Poverello 仅生成并复制该命令——它从不执行该命令，这也不证明特定 Claude Code 版本会遵守这些变量（最终确认需要 Claude Code 诊断或观察到的压缩行为）。

### 多语言

按文件的语言架构，通过 `import.meta.glob` 自动发现：

```
gui/src/i18n/lang/
  en.ts      英语（规范 — 定义 TranslationKey 类型）
  ja.ts      日语
  zh-CN.ts   中文(简体)
  zh-TW.ts   中文(繁体)
  ko.ts      韩语
  fr.ts      法语
  de.ts      德语
  es.ts      西班牙语
```

添加语言: 复制 `en.ts`，翻译，重新构建。无需修改代码。

### config.json 参考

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

每个提供商或 OpenRouter 模型集也可以通过 `claude_code: { "auto_compact": { "mode": "auto" } }` 设置默认上下文模式。路由的有效模式取提供商/模型集的值，回退到全局块；`resolve_claude_code_auto_compact` 返回解析结果。
