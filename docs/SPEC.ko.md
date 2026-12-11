[English](../SPEC.md) | [日本語](SPEC.ja.md) | [中文(简体)](SPEC.zh-CN.md) | [中文(繁體)](SPEC.zh-TW.md) | [한국어](SPEC.ko.md) | [Français](SPEC.fr.md) | [Deutsch](SPEC.de.md) | [Español](SPEC.es.md)

# SPEC: Poverello Coding Tools

> **v0.26.0:** Codex Autocode, Codex Skills & Rules 및 공용 CLI Tools를 추가했습니다. Gemini는 기본 비활성화된 선택 리뷰어이며 Settings > CLI Tools에서 활성화해도 선택되거나 실행되지 않습니다. 설치와 인증 상태는 분리됩니다. Node.js/npm은 감지하지만 자동 설치하지 않습니다. Auto-Converge는 숨김, production dispatch 비활성화, Stage 2 미검증 상태입니다.
> **v0.26.1:** 비대화형 CLI 및 Node.js/npm 상태 확인은 콘솔 창을 열지 않으며 탭 전환 시 짧은 캐시 결과를 재사용합니다. `0xC0000142`를 포함한 Windows 프로세스 초기화 오류를 명시적으로 보고하고, 사용자가 요청한 로그인은 계속 대화형으로 실행합니다.
> **v0.26.2:** Codex Autocode는 현재 세션에서 Codex가 수행하는 작업과 외부 리뷰어를 구분합니다. 우선 리뷰어는 유효한 판정이 서로 다를 때만 판정하며, DeepSeek Harness의 headless 설정과 도구 제한은 Windows OS 수준의 파일 시스템·네트워크 격리를 증명하지 않습니다. 진단 로그와 과거 Skill 템플릿의 안전한 업데이트를 제공합니다.
> **v0.27.0:** 저장소별 Active Plan 선택, 화면별 Planner / Reviser 지정, 재개 전에 식별 정보와 미해결 문제를 fail-closed 방식으로 검사하는 체크포인트 기능을 추가합니다. OpenRouter Tencent Hy4 모델 및 가격 메타데이터를 추가하고 Antigravity Nerf 설정을 GUI로 통합하며 기존 슬래시 명령을 종료합니다. 앱 자동 업데이트는 활성화되어 있지 않습니다.
> **v0.27.2:** Antigravity Autocode와 Codex Autocode에 서로 독립적인 계획 폴더 위치 설정을 추가했습니다. 각 위치를 계획 작업 전반에서 일관되게 사용하며, 미설정 시 앱 작업 디렉터리로 암묵적으로 대체하지 않습니다. 기존 Markdown 계획 파일을 직접 선택해 편집기에서 열 수 있습니다. 활성 계획의 절대 경로와 상태가 표시되고, 파일 선택기는 해당 계획 폴더에서 시작합니다.
> **v0.27.3**: Antigravity Autocode와 Codex Autocode에 서로 독립적인 프로젝트-계획 행을 추가합니다. 각 화면에는 기본 행이 항상 있으며 선택적으로 두 번째 행을 추가할 수 있습니다. 선택한 `.md` 계획은 해당 파일을 포함하는 Git 저장소와 연결되고 두 화면은 각자의 선택을 독립적으로 저장합니다. 계획 폴더 설정은 Active Plan이 없을 때 파일 선택기의 시작 폴더만 지정하며, 선택 범위를 제한하거나 프로젝트 루트를 정하지 않습니다. 선택적 행을 제거해도 Poverello 연결 정보만 해제되고 파일은 삭제되지 않습니다.
> **v0.28.0**: 기본 및 보조 프로젝트 계획 슬롯을 동등하게 선택할 수 있게 하고, Antigravity 프로젝트별 AgentOpt 제어, FAST / BALANCED / STRICT 직접 프리셋, 사용자 지정 설정 편집기를 추가합니다. 관리되는 `pov-direct.md` 규칙을 설정에서 설치하거나 복구할 수 있습니다. GPT-6.2 Sol을 Codex CLI Reviewer로 추가하고 GPT-6.2 Sol / Sol Pro / Astra / Astra Pro를 OpenRouter 카탈로그에 추가합니다. 지원되는 Windows 정식 빌드는 GitHub Releases의 서명된 업데이트를 지원하며 개발 빌드에서는 업데이트 기능을 사용하지 않습니다.

> **v0.28.7:** 재사용하기 쉽도록 Gateway API 설정을 모듈화하고, 확인 후 실행하는 Windows용 Antigravity CLI 설치 기능을 추가합니다. DeepSeek Harness CLI 설치 및 업데이트에는 최대 10분 제한과 npm 로그 경로 안내를 적용해 상태 확인을 개선합니다.

## 개요

여러 제공자의 Anthropic 호환 엔드포인트를 통해 Claude Desktop / Claude Code API 요청을 라우팅하는 가벼운 프록시 + GUI 관리 도구입니다.

### 아키텍처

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

#### 설계 원칙

- **Claude Code 전용 로컬 LLM**: Claude Code CLI는 API 키 없이 로컬 Ollama loopback 인스턴스(`http://127.0.0.1:11434/v1`)로 독립 라우팅할 수 있습니다. `claude_code.active_route`(`gateway` 또는 `ollama`)로 제어하며 Claude Desktop 및 MCP와 완전히 격리됩니다.
- **쉘 모델 + 제공자 선택**: Claude Desktop에는 항상 `claude-opus-5` / `claude-sonnet-5` / `claude-haiku-4-5`가 표시됩니다. 실제 LLM은 GUI에서 선택합니다 (DeepSeek / MiniMax / Kimi / MiMo / OpenRouter). 활성 제공자의 모델 매핑이 라우팅에 사용됩니다.
- **OpenRouter 지원**: Poolside Laguna S/XS 기본값을 사용하여 OpenRouter의 Anthropic 호환 엔드포인트로 라우팅합니다. 전용 thinking 모드 컨트롤(Max/On/Off)은 요청 시 OpenRouter의 `reasoning` 형식으로 변환됩니다.
- **활성 제공자만 API 키 필요**: v0.5.0부터 시작 시 라우팅 테이블에서 참조하는 제공자만 확인합니다. 비활성 제공자의 키는 필요하지 않습니다.
- **가벼운 프록시**: `model` 필드 외에는 아무것도 수정하지 않습니다. SSE는 바이트 단위로 그대로 전달됩니다.
- **무손실 전달**: 메시지 본문, 도구 호출, thinking 블록이 수정 없이 전달됩니다.
- **Windows 네이티브 GUI**: Tauri v2 + React 19 + TypeScript. Rust 백엔드, Vite + React 19 프론트엔드.
- **외부 의존성 제로**: v0.3.0부터 프록시가 Tauri 바이너리에 내장됩니다. Python이 필요하지 않습니다.
- **다국어**: 8개 언어 지원 (en, ja, zh-CN, zh-TW, ko, fr, de, es). `lang/`에 파일을 넣으면 새 언어가 추가됩니다. 첫 실행 시 언어 선택기.
- **Direct DeepSeek 모델**: 정규 API ID는 `deepseek-flash`와 `deepseek-v4-pro`이며, 현재 공식 가격 페이지에는 각각 DeepSeek-V4.1-Flash-1017과 DeepSeek-V4-Pro-0813으로 기재되어 있습니다. 두 모델은 Anthropic Messages 호환 엔드포인트, 도구 호출, 1M 컨텍스트 및 최대 384K 출력 토큰을 지원합니다. Flash는 비전 입력을 지원하지만 Pro는 지원하지 않습니다. 구형 ID `deepseek-v4-flash` 및 `deepseek-v4-flash-vision-exp`는 DeepSeek에서 Flash 별칭으로 계속 허용되며, Poverello 기본 설정은 정규 ID를 사용합니다. 공식 자료 간 Pro 라우팅 및 청구 설명이 다르며, Poverello는 공개 요금을 표시하지만 요청별 실행 모델이나 청구액은 확인할 수 없습니다. [가격 페이지](https://api-docs.deepseek.com/quick_start/pricing/)와 [9월 10일 공지](https://api-docs.deepseek.com/news/news260910/)를 참조하세요.
- **기능 감지**: OpenRouter API에서 가져온 실시간 기능 플래그 (supports_image_url, supports_image_base64, supports_video_url, supports_video_base64)를 config.json에 저장합니다.
- **피크/밸리 가격 인식**: DeepSeek 및 OpenRouter의 피크 시간대를 현지 시간대로 표시합니다.
- **DeepSeek 추론 및 가격 캘린더**: Thinking 모드에서는 Low / High / Max를 `output_config.effort`로 전송하고 Normal 모드에서는 추론을 비활성화합니다. 평일 UTC 01:00–04:00 및 06:00–10:00(중국 공휴일 제외)이 피크이며 주말과 공휴일은 종일 비피크입니다. Poverello는 확인된 2026년 중국 공휴일과 대체 근무일을 포함하며 캘린더 상태(`current` / `update_due` / `expired`)를 표시합니다. 미포함 연도는 일반 요일/시간대 규칙으로 대체합니다. DeepSeek는 Orchestrator 비용 추정 대상이 아닙니다.
- **MiniMax-M3 thinking 토글**: MiniMax-M3는 Anthropic 호환 API를 통해 Thinking ON/OFF를 지원합니다 (`thinking: {"type":"adaptive"}` / `{"type":"disabled"}`). M2.x 모델은 Thinking 전용으로 유지됩니다. 시작 시 마이그레이션은 기존 사용자의 레거시 `thinking_only` → `thinking`을 변환합니다.
- **Xiaomi MiMo-V2.6 지원**: MiMo-V2.6-Flash, MiMo-V2.6-Pro, MiMo-V2.6-Pro-UltraSpeed가 Direct MiMo 제공자 모델로 추가되었습니다. 세 모델 모두 1,000,000토큰 컨텍스트 창과 네이티브 멀티모달 지원(텍스트, 이미지, 동영상)을 갖습니다. 기본 제공 기본 라우트: Opus 5 → `mimo-v2.6-pro` (Thinking), Sonnet 5 → `mimo-v2.6-pro` (Normal), Haiku 4.5 → `mimo-v2.6-flash` (Thinking). MiMo는 Normal/Thinking 토글만 지원하며 추론 강도 레벨은 없습니다 (`supportsReasoningEffort: false`).
- **MiMo V2.5 하위 호환성**: 레거시 `mimo-v2.5`, `mimo-v2.5-pro`, `mimo-v2.5-pro-ultraspeed`는 원래 기능을 유지하면서 정적으로 계속 인식됩니다. 수정되지 않은 기존 기본 라우트는 시작 시 V2.6으로 자동 마이그레이션됩니다. 사용자가 커스터마이즈한 라우트 대상, thinking 모드, default_model 설정은 보존됩니다. `models` 객체 없이 `model_map`을 사용하는 레거시 구성은 제공자 전체 플래그로 폴백하는 대신 정적 기능 리졸버(`try_resolve_static_model_capabilities`)에서 라우트별 기능을 해결하여, 레거시 구성에서도 V2.6 라우트가 올바른 동영상 기능을 받도록 보장합니다.
- **응답 모델 ID 정규화**: API 응답(SSE 스트리밍 및 비스트리밍 모두)의 업스트림 모델 이름을 Anthropic 공식 모델 이름으로 다시 씁니다. config.json의 `normalize_response_model_identity`와 런타임 `AtomicBool`로 제어됩니다. 서버 설정 저장과의 상호 오염을 피하기 위해 독립적인 저장 명령(`update_normalize_model_identity`)을 사용합니다.
- **구조화된 통신 로깅**: `tracing` + `tracing-appender`가 `%APPDATA%\Poverello\Communication-Logs\proxy-*.log`에 구조화된 로그를 기록합니다. 각 요청은 `AtomicU64` 카운터에서 상관관계 ID를 받습니다. 로그 항목에는 요청 모델, 게이트웨이 모델, 업스트림 모델, 정규화 결과 및 건너뛴 이유가 포함됩니다. 민감한 데이터(프롬프트, 본문, API 키)는 기록되지 않습니다.
- **PEAK 배지**: 피크 가격 모델에 대해 대시보드에 색상 구분된 분홍색 배지를 표시합니다.
- **UTC 오프셋 표시**: 시간대 선택기에서 각 옵션 옆에 동적 UTC 오프셋(예: UTC+09:00)을 표시합니다.
- **Laguna S/XS 2.1 토큰 상한 실패 감지**: SSE 스트림과 비스트리밍 응답 모두에서 `stop_reason: "max_tokens"`가 있는 추론 전용 응답을 감지합니다. 사용 가능한 텍스트나 도구 호출을 생성하지 않고 턴당 토큰 상한에 도달하면 경고를 기록합니다. OpenRouter를 통해 모든 Poolside Laguna 모델에 사용할 수 있습니다.
- **Poolside thinking:disabled 전달**: 클라이언트가 보낸 `thinking: { type: "disabled" }`를 Poolside 모델의 OpenRouter `reasoning: { enabled: false }` 형식으로 변환하여, 저장된 설정이 없어도 disabled thinking이 올바르게 전달되도록 합니다.
- **Laguna Opus 기본값 마이그레이션**: 일회성 멱등 마이그레이션으로 `poolside/laguna-s-2.1` OpenRouter 사용자의 `claude-opus-5` 기본값을 thinking 켜짐에서 일반 모드로 변경합니다. 새 설치 템플릿은 업데이트된 기본값을 반영합니다.
- **OpenRouter 다중 프로필**: 사용자당 여러 OpenRouter 프로필을 지원하며, 각 프로필은 자체 API 키와 모델 구성을 가집니다. 프로필 CRUD는 Tauri 명령을 통해 수행됩니다. 대시보드 또는 설정에서 활성 프로필을 전환합니다. 프로필은 드래그 앤 드롭으로 재정렬할 수 있고 숨길 수 있으며 설정된 순서대로 저장됩니다.
- **OpenRouter 대시보드 카드**: 대시보드는 표시되는 각 OpenRouter 프로필당 카드 하나를 만들며, 프로필이 없으면 대체 카드를 표시합니다. 모델 요약은 OpenRouter 표시용으로만 첫 번째 `/` 이전의 벤더 네임스페이스를 숨깁니다. 라우팅을 위한 전체 업스트림 ID는 그대로 유지됩니다.
- **OpenRouter 모델 레지스트리**: 사전 구성된 기능(비전, 비디오, thinking 정책, 추론 강도), 벤더 그룹화 및 가격 데이터를 포함하는 알려진 OpenRouter 모델의 로컬 내장 레지스트리(`model_capabilities.rs`, `builtinOpenRouter.ts`). 실시간 API 호출 없이 모델 분류에 사용됩니다.
- **OpenRouter 가격 세부 정보**: 내장 가격 데이터는 GPT-5.6 Sol, Terra, Luna 및 Pro 변형을 포함한 프롬프트, 출력 및 캐시된 입력 요금의 현재 값과 수정된 표준 값을 지원합니다. GUI는 프로모션 및 표준 요금이 모두 제공되면 함께 표시합니다.
- **GPT-5.6 모델 지원**: OpenRouter 프로필은 Sol, Terra 및 Luna 모델 변형을 사용할 수 있으며, 기능 인식 thinking 컨트롤과 해당되는 경우 장문 컨텍스트 요금에 대한 가격 메모를 지원합니다. 내장된 OpenAI GPT-5.6 Balanced 프로필은 새 설치 시 Opus 5 → GPT-5.6 Sol, Sonnet 5 → GPT-5.6 Terra, Haiku 4.5 → GPT-5.6 Luna로 라우팅하며 세 라우트 모두에서 Thinking High 추론 강도를 사용합니다. 기존 저장된 라우팅은 자동으로 변경되지 않습니다.
- **대시보드 기반 창 크기 조정**: 초기 및 행 수 변경 시 3열 그리드의 표시되는 대시보드 카드에서 창 높이를 계산합니다. 계산은 카드 높이, 그리드 간격, 네이티브 최소 크기, 모니터 작업 영역, DPI 배율 및 창 장식 요소를 고려하며, 행 수가 변경되지 않은 경우 수동 크기 조정을 유지합니다.
- **지역화된 NSIS 설치 프로그램**: Windows 설치 프로그램은 영어, 일본어, 중국어(간체), 중국어(번체), 한국어, 프랑스어, 독일어 및 스페인어 언어 선택을 제공하며 Poverello 애플리케이션 아이콘을 포함합니다.
- **회귀 테스트 커버리지**: Vitest 커버리지에는 OpenRouter 프로필 순서 및 저장 경쟁 조건, 프로덕션 가격 데이터, 대시보드 카드 수 의미론 및 모니터 인식 창 크기 조정이 포함됩니다.
- **OpenRouter를 통한 새 제공자**: InclusionAI 및 StepFun이 전용 기능 플래그, thinking 모드 컨트롤 및 벤더 그룹화와 함께 OpenRouter 모델 제공자로 추가되었습니다.
- **Tencent Hy3 thinking 모드**: Tencent의 Hunyuan 모델에 대한 Low/High 추론 강도 지원. proxy.rs의 thinking 모드 변환은 `thinking_mode`를 OpenRouter의 `reasoning` 형식으로 매핑합니다. UI는 Low/High를 드롭다운 옵션으로 표시합니다.
- **Kimi K3 수정**: 기능 정의에서 하드코딩된 `forced_reasoning_effort`를 제거했습니다. 고정 "Max" 표시를 구성 가능한 드롭다운 선택기로 대체했습니다. 기본값은 저장된 설정에서 가져오며 "max"로 대체됩니다.
- **설정 쓰기 직렬화**: 모든 설정 쓰기 Tauri 명령은 `Mutex` 가드와 함께 `execute_serialized_config_mutation`을 통해 직렬화됩니다. `ConfigState` 구조체는 검증과 함께 `applied_config`, `in_flight_config` 및 `pending_ops` 추적을 제공합니다. 여러 설정 변경이 동시에 저장될 때 경쟁 조건을 방지합니다.
- **OpenRouter UI 경쟁 조건 수정**: (1) `syncUiFromSavedRouteRef` 최신 콜백 ref가 오래된 클로저가 새 라우트의 UI를 덮어쓰는 것을 방지합니다. (2) `rollbackRouteId` 가드가 라우트 간 Phase 2 롤백을 방지합니다. (3) `useRouteSaveGeneration` 훅이 모든 핸들러에 `begin()`/`isCurrent()` 세대 가드를 제공합니다. (4) 저장 큐 훅(`useOpenRouterSaveQueue`)은 드레인 루프, 대체 감지 및 재시작 OR-집계를 제공합니다.
- **개발/안정 앱 ID 격리**: `paths.rs`의 `AppChannel` 열거형(`Stable`/`Dev`)이 별도의 식별자(`com.soheidon.anthro-bridge` vs `.dev`), 설정 디렉터리(`Poverello` vs `Poverello Dev`) 및 캐시 경로를 선택합니다. 개발 채널은 `tauri.dev.conf.json`을 사용합니다. NPM 스크립트: `npm run dev` (dev), `npm run dev:stable` (stable).
- **설정 템플릿 내장**: `include_str!()`이 컴파일 시점에 `config_template.rs`를 내장하여 번들된 `config.json`에 대한 런타임 의존성을 제거합니다. `merge_bundled_providers`는 타입화된 오류 처리가 있는 `Result`를 반환합니다.
- **프론트엔드 회귀 테스트**: `QueueHarness` 및 `GenerationHandlerHarness`를 사용한 OpenRouter 저장 경쟁 조건에 대한 vitest 회귀 테스트 7개. 테스트 범위: 최신 콜백 ref, 라우트 간 롤백 가드, ID 캡처, 새로고침 재시도(실패 + 성공 경로), 진행 중 대체 및 세대 가드.
- **Claude Code 컨텍스트 관리**: Claude Code용 모델 인식 자동 압축. `resolve_effective_auto_compact`는 각 표준 라우트(claude-opus-5, claude-sonnet-5, claude-haiku-4-5)를 업스트림 모델로 확인하고, 정적 `model_catalog.json` 레지스트리에서 각 모델의 컨텍스트 용량을 조회하며, Auto 모드에서는 알려진 가장 작은 용량을 안전한 컨텍스트 창으로 사용합니다. 컨텍스트 제어는 세 용량이 모두 알려진 경우에만 적용됩니다(그렇지 않으면 상태는 Incomplete). 헤더 토글로 컨텍스트 관리를 켜거나 끕니다. 고급 모드와 임계값은 `config.json`의 `claude_code.auto_compact` 아래에 설정됩니다. 모드: `auto`, `manual` (`window_tokens`), `claude_default`.
- **Claude Code 실행 명령 생성**: `build_claude_code_launch_command`는 게이트웨이 연결 변수(`ANTHROPIC_BASE_URL`은 로컬 게이트웨이를 가리킴, `ANTHROPIC_AUTH_TOKEN` = `sk-local-gateway`)와 Claude Code 컨텍스트 제어 변수(`CLAUDE_CODE_AUTO_COMPACT_WINDOW`, `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`)를 결합한 완전한 PowerShell 명령을 생성합니다. 컨텍스트 관리가 비활성화되거나, 불완전하거나, Claude 기본값으로 설정된 경우 명령은 `Remove-Item Env:... -ErrorAction SilentlyContinue`로 오래된 컨텍스트 변수를 제거하여 이전에 설정된 세션 값이 새 실행에 누출되지 않도록 합니다. Claude 설정 패널의 "Claude Code 실행 명령 복사" 버튼은 명령을 클립보드에 복사합니다. Poverello는 명령을 생성하고 복사만 합니다 — 실행하지는 않습니다.
- **공유 모델 라우팅 모듈**: `model_routing.rs`는 라우트-업스트림 확인을 `proxy.rs`와 컨텍스트 리졸버가 공유하는 순수 함수로 추출하여, 컨텍스트 창이 프록시가 실제로 전달하는 것과 동일한 업스트림 모델로 확인되도록 보장합니다.
- **컨텍스트 용량 레지스트리**: `model_catalog.json`은 내장된 직접 제공자 모델(DeepSeek, MiniMax, Kimi, MiMo V2.6 및 V2.5)과 내장된 OpenRouter 모델(Poolside, Tencent, InclusionAI, StepFun, OpenAI GPT-6.2, GPT-6.1, GPT-6, GPT Astra Latest, GPT-5.6 및 Google Gemini)을 포함하는 알려진 컨텍스트 용량의 정적 레지스트리입니다. 알 수 없는 사용자 지정 OpenRouter 모델은 유효한 라우트 대상으로 유지되지만, 메타데이터가 추가되거나 수동 모드가 구성될 때까지 컨텍스트 관리를 Incomplete로 보고합니다.
- **Google Gemini 모델 지원**: OpenRouter 프로필은 가격 및 기능 데이터가 내장된 Gemini 3.1 Pro Preview와 Gemini 3.7 Flash를 지원합니다. Gemini 3.7 Flash는 프로모션 가격과 취소선으로 표시된 일반 가격을 함께 보여줍니다.
- **GLM(Z.ai) 직접 제공자 지원**: 설정된 `ZAI_API_KEY`(또는 Poverello 키 설정)를 사용해 Z.ai의 Anthropic 호환 엔드포인트로 요청합니다. Poverello는 키 종류, Coding Plan 구매 이력, 계정 허용 여부 또는 결제 자격을 판별하지 않습니다. 사용 전 [Z.ai 최신 설정 안내](https://zcode.z.ai/en/docs/configuration)를 확인하세요. 모델은 `glm-5.3`, `glm-5.3-flash`, `glm-5.3-flashx`, `glm-5.2`입니다. GLM-5.3 계열은 항상 Thinking이며 추론 강도(`low`, `high`, `max`)를 선택할 수 있고, GLM-5.2는 Normal/Thinking 전환을 지원합니다. 빈 응답 또는 Thinking만 있는 응답은 Orchestrator와 MCP에서 명시적 제공자 오류로 fail-closed 처리됩니다.
- **v0.25.3 모델 및 Thinking 안전 제어**: MiniMax M3.1 Flash, Kimi K3.1 Pro / Highspeed, GLM-5.3 Direct 모델을 추가하고 Kimi Code K3.1 ID를 분리합니다. 8개 ID는 Thinking 전용이며 비활성화 요청은 upstream 전송 전에 거부됩니다. Kimi Code medium은 high, xhigh는 max로 정규화됩니다. 가격 기준일은 2026-10-31이며 Kimi USD 값은 CNY 참고 환산값이고 OpenRouter 런타임 가격이 우선합니다.
- **Antigravity Autocode 및 Skills & Rules (v0.25.4)**: External Review와 Customize Coding Settings는 상단 Antigravity Autocode 탭에 있습니다. Reviewer 프리셋 대신 Codex CLI와 DeepSeek Harness를 직접 구성합니다. Codex 계정 식별, 인증 방식/상태, 설정 profile은 구분하며 식별할 수 없는 계정을 추측하지 않습니다. Settings > Antigravity Skills & Rules에서 Workflow Commands(확인 및 백업을 포함한 복구), CLI Tools, Task Presets, Global Rules 및 Nerf Skills를 관리합니다. OpenRouter에 GPT-6.1 Terra와 Terra Pro의 기능, 추론, 가격 메타데이터를 추가했습니다. Reviewer Policy는 schema v3를 사용하며 기본값은 none(외부 리뷰어 없음)입니다. none, codex_only, codex_plus_deepseek를 지원하고 이전 Reviewer 프리셋은 무시합니다.
- **Codex Autocode 및 Skills & Rules (v0.26.0)**: 상단 Codex Autocode 탭에서 Codex Workflow Skills 리뷰어를 구성합니다. Settings > Codex Skills & Rules에서 세 가지 Codex 네이티브 Skill과 CODEX_HOME/AGENTS.md의 Poverello 관리 영역을 관리합니다. 공용 Settings > CLI Tools에서 Node.js/npm, Codex CLI, Gemini CLI, DeepSeek Harness를 관리합니다. Gemini는 기본 비활성화이며 활성화만으로 선택되거나 실행되지 않습니다.
- **Windows CLI 프로세스 처리 (v0.26.1)**: 비대화형 CLI 및 Node.js/npm 상태 확인에서 콘솔 창을 숨기고 화면 이동 중 유효기간이 있는 메모리 캐시 결과를 공유합니다. `0xC0000142`와 같은 초기화 오류를 명시적으로 표시합니다. 사용자가 직접 요청한 로그인은 대화형으로 유지됩니다. 개별 환경에서 과거 오류의 원인을 모두 확인했다고 주장하지 않습니다.
- **Codex 리뷰 및 진단 (v0.26.2)**: Codex의 현재 세션 내 작업과 외부 리뷰를 분리합니다. 우선 리뷰어는 유효한 판정 간 불일치만 조정하며, 실패·미완료 리뷰나 해결되지 않은 차단 지적을 무시할 수 없습니다. DeepSeek 설정 overlay는 OS 강제 격리를 증명하지 않습니다. JSONL 진단과 백업·확인 절차가 있는 과거 Skill 템플릿 업데이트를 제공합니다.
- **Anthropic 공식 직접 제공자**: `ANTHROPIC_API_KEY`로 `https://api.anthropic.com`에 직접 연결하고 네이티브 Messages 프로토콜을 변환 없이 전달합니다. 검증된 모델 카탈로그, 스트리밍/비스트리밍 토큰 한도 진단, 네이티브 샘플링 매개변수 검증을 지원합니다.
- **멀티 제공자 게이트웨이 프로필(`gateway_profile`)**: 표준 Claude 경로(`claude-opus-5`, `claude-sonnet-5`, `claude-haiku-4-5`)마다 독립적인 제공자와 모델을 지정합니다. `active_provider`와 `active_gateway_profile_id`로 활성화하고 `gateway_profiles`에 프로필을 저장하며, 기능 검사와 Claude Code 자동 압축용 컨텍스트 계산에 통합됩니다.
- **정식 Poverello Skills 및 MCP 네임스페이스**: 정식 도구는 `poverello/plan`, `poverello/revise`, `poverello/review`, 명령은 `/pov-mcp-plan`, `/pov-mcp-revise`, `/pov-mcp-review`입니다. Antigravity에 `poverello` 서버 키를 추가 등록하며, 하위 호환성을 위해 `anthro-bridge`와 기존 `/anthro-*` Skills도 유지합니다. 단일 파일 수명주기를 안전하게 관리합니다. 직접 MCP Skill 3개와 함께 상위 워크플로 Skill `/pov-full-cycle`, `/pov-plan-only`, `/pov-build-review`도 제공합니다.
- **Orchestrator 정규화 사용량 및 비용 엔진**: 지원되는 사용량 필드(`input_tokens`, `output_tokens`, `raw_total_tokens`, `cache_read_tokens`, `cache_write_tokens`)를 RunJournal 및 감사 기록에 저장합니다. 누락되거나 잘못된 값은 미상으로 유지하고 캐시 생성량은 `cacheWriteTokens`로 직렬화합니다. 현재 비용 추정은 캐시 버킷이 명시적으로 0인 적격 Anthropic Direct Opus 5.5/Sonnet 5.5 Planner–Reviewer 디스패치에만 적용되며, 다른 경우는 무료가 아니라 미산정입니다. 금액은 정수 나노달러(`amount_nanos: u64`)로 계산해 10진 문자열로 직렬화하고 부동소수점 연산은 사용하지 않습니다. 요금표 ID・제공자・모델・통화를 정확히 검증하고, 불일치는 fail-closed로 미산정 처리합니다. `RunCostSummary`는 `Complete`/`Partial`/`Unavailable`이며 `list_journals()`는 읽을 때마다 불변 디스패치 기록에서 다시 집계합니다.
### GUI 관리 도구

Tauri v2 + React 19 + TypeScript. 상단 탐색: Gateway (Dashboard), MCP, Antigravity Autocode, Codex Autocode, Settings. Antigravity Autocode에는 External Review와 Nerf 코딩 설정이 있고, Codex Autocode는 Codex Workflow Skills의 리뷰어를 설정합니다. Settings에는 General, CLI Tools, Claude Desktop, Antigravity MCP, Antigravity Skills & Rules, Codex Skills & Rules가 있습니다. Antigravity Skills & Rules는 Workflow Skills와 Global Rules를 관리하며, 이전 `/pov-nerf-balanced` 및 `/pov-nerf-lightweight` 명령은 제거되었습니다. Codex Skills & Rules는 세 가지 Codex Workflow Skills와 CODEX_HOME/AGENTS.md의 Poverello 관리 영역을 관리합니다. Orchestrator와 Auto-Converge는 일반 탐색에서 숨겨져 있으며 내부 상태와 경로는 유지됩니다. 프로덕션 dispatch는 비활성화되어 있고 Stage 2 격리는 검증되지 않았습니다.

```
+------------------------------------------+
|  Poverello                   |
|  [게이트웨이 시작/중지] [상태]    [=]     |
+------------------------------------------+
|  대시보드                                 |
|  +- LLM 제공자 선택 ------------------+|
|  | [DeepSeek] [MiMo] [MiniMax] [Kimi]   ||
|  +- 상태 --------------------------------+
|  | 포트 4000 | API 키 | 게이트웨이 URL   ||
|  | 모델 라우팅 테이블                    ||
|  +- 최신 로그 ---------------------------+
|  | Pro/Flash 카운터가 있는 로그 뷰어     ||
|  +---------------------------------------+
+------------------------------------------+

설정 (=):
  +- 언어 ------------------------------+
  | 드롭다운으로 즉시 전환               |
  +- API 키 -----------------------------+
  | 제공자별 API 키 관리                  |
  +- Claude Desktop 설정 ----------------+
  | 설정 JSON 생성, 복사,                 |
  | 설정 파일 감지                        |
  +- 게이트웨이 설정 -------------------+
  | config.json 편집기 (고급)             |
  +---------------------------------------+
```

### Active Plan 및 워크플로 역할 관리

- Active Plan 컨텍스트는 Antigravity Autocode와 Codex Autocode에서 독립적입니다. 각 화면에는 기본 프로젝트-계획 행이 항상 있으며 선택적으로 두 번째 행을 추가할 수 있습니다(최대 2개). 선택한 Markdown 파일은 해당 파일을 포함하는 Git 저장소와 연결됩니다. 두 번째 행을 제거해도 Poverello 연결 정보만 해제되며 프로젝트와 계획 파일은 삭제되지 않습니다.
- Workflow Skills는 화면별 역할 지정을 읽습니다. 필요한 역할이 없거나 지원되지 않거나 사용할 수 없으면 다른 역할로 암묵적으로 대체하지 않고 중지합니다. 역할 지정만으로 에이전트를 시작하거나 리뷰 안전 게이트를 우회하지 않습니다.
- 체크포인트는 Active Plan에 워크플로 상태, 완료 작업, 수정 파일, 검증 결과, 리뷰 상태 및 다음 작업을 기록합니다. 재개 전에 저장소 식별 정보, Active Plan 경로, 계획 revision과 파일 식별 정보, 미해결 지적 및 수정 파일 상태를 검증하며 불일치 시 fail-closed로 중지합니다.
- 계획 후보 반영, 감사 기록 추가 및 체크포인트 저장은 예상 파일 식별 정보와 SHA-256을 모두 사용하는 CAS로 보호됩니다. 관련 IPC 명령은 `apply_plan_candidate`, `append_plan_audit_trail`, `save_plan_checkpoint`, `get_plan_checkpoint`, `verify_plan_resumption`입니다.
- Antigravity와 Codex는 프로젝트-계획 행을 서로 독립적으로 저장합니다. 별도의 계획 폴더 설정은 Active Plan이 없을 때 파일 선택기의 시작 폴더만 지정하며, 선택 범위나 실제 저장소 루트를 제한하지 않습니다. 선택한 계획이 다른 Git 저장소에 있으면 해당 파일을 기준으로 저장소 루트를 확인합니다.
- Active Plan이 있으면 파일 선택기는 해당 계획 파일이 있는 폴더에서 열립니다. 없으면 설정된 시작 폴더를 사용하고, 설정도 없으면 네이티브 파일 선택기가 운영체제 기본 폴더를 사용합니다. 앱 작업 디렉터리를 계획 루트로 취급하지 않습니다. 각 행의 계획 및 저장소 연결은 화면별로 저장됩니다. 선택적 행을 제거해도 연결된 파일은 변경되지 않습니다.

### Antigravity AgentOpt 및 Poverello 규칙 관리

- Antigravity의 두 프로젝트-계획 슬롯은 AgentOpt 대상 폴더, 활성화/비활성화 상태, 설정을 각각 독립적으로 보유합니다. 기본적으로 각 슬롯은 계획에서 선택한 프로젝트를 따르며, 수동 대상 경로는 해당 슬롯에만 적용되는 예외입니다.
- FAST, BALANCED, STRICT는 각 프리셋이 관리하는 검증 값을 즉시 적용하고 다시 읽어 확인합니다. Custom은 상세 편집기를 엽니다. 그 외의 알려진 필드와 알 수 없는 필드는 보존됩니다.
- Settings > Antigravity Skills & Rules에서 관리되는 전역 `pov-direct.md` 규칙을 설치하거나 안전하게 복구할 수 있습니다. 인식되지 않거나 사용자가 관리하는 내용은 덮어쓰지 않고 보호합니다.

### OpenAI GPT-6.2 카탈로그 및 Reviewer 지원

- OpenRouter 카탈로그에 `openai/gpt-6.2-sol`, `openai/gpt-6.2-sol-pro`, `openai/gpt-6.2-astra`, `openai/gpt-6.2-astra-pro`가 모델별 기능 및 추론 메타데이터와 함께 포함됩니다. Pro 변형은 별도의 모델 ID를 사용합니다.
- GPT-6.2 Sol을 Codex CLI Reviewer로 사용할 수 있습니다. 지원되는 Reviewer 모델은 지원되는 추론 강도만 표시하며, 저장된 레거시 `none` 값은 다른 설정을 바꾸지 않고 `low`로 마이그레이션됩니다.

### 서명된 애플리케이션 업데이트

- 지원되는 Windows 정식 빌드는 Tauri Updater를 사용해 GitHub Releases를 확인하고 운영 `latest.json` 엔드포인트에서 서명된 업데이트를 다운로드하고 설치합니다. 개발 빌드에서는 업데이트 기능을 비활성화합니다. 릴리스에는 버전이 표시된 설치 프로그램, 해당 `.sig` 서명, `latest.json`이 포함되어야 하며 버전, 서명, 매니페스트, 태그 및 에셋이 서로 일치해야 합니다. 초안 릴리스는 `latest` 엔드포인트에서 제공되지 않습니다.

### Tencent Hy4 및 Antigravity Nerf 설정

- OpenRouter 선별 카탈로그에 `tencent/hy4`를 추가했습니다. 1,048,576-token 컨텍스트, 이미지 URL/base64 입력, Thinking / High 추론 설정을 지원합니다. 기본 `OpenRouter: Tencent` 프로필은 Opus 경로에 Hy4를 사용하며 General 가격표에는 2026-11-08 기준 참고 가격을 표시합니다.
- Nerf 설정은 Antigravity Autocode에서 관리합니다. 기존 `/pov-nerf-balanced` 및 `/pov-nerf-lightweight` 명령은 종료되었습니다.
- v0.27.0에는 앱 자동 업데이트가 구성되어 있지 않았습니다. v0.28.0부터 지원되는 Windows 정식 빌드는 서명된 GitHub Releases 업데이트를 사용하며 개발 빌드에서는 업데이트 기능이 계속 비활성화됩니다.

### Tauri 명령

| # | 명령 | 타입 | 설명 |
|---|------|------|------|
| 1 | `check_health` | async | 프록시 헬스 체크 |
| 2 | `check_gateway_status` | sync | 포트 4000 + tokio 태스크 활성 상태 |
| 3 | `check_api_key` | sync | 활성 제공자 API 키 상태 |
| 4 | `set_env_api_key` | sync | setx로 API 키 영구 저장 |
| 5 | `get_port_4000_process` | sync | netstat으로 포트 4000의 PID 가져오기 |
| 6 | `read_config` | sync | config.json 읽기 |
| 7 | `read_config_raw` | sync | 원시 config.json 텍스트 + 인코딩 감지 |
| 8 | `write_config` | sync | config.json 저장 (UTF-8 / Shift-JIS) |
| 9 | `read_latest_log` | sync | 최신 로그 읽기 |
| 10 | `read_log` | sync | 지정된 로그 파일 읽기 |
| 11 | `list_logs` | sync | 로그 파일 목록 |
| 12 | `create_new_log` | sync | 새 로그 파일 생성 |
| 13 | `open_logs_folder` | sync | 로그 폴더 열기 |
| 14 | `open_path` | sync | 임의 경로 열기 |
| 15 | `find_claude_configs` | sync | Claude Desktop 설정 파일 자동 감지 |
| 16 | `start_proxy` | sync | 프록시 시작 (설정 확인 -> 실행 -> 포트 확인) |
| 17 | `stop_proxy` | sync | 프록시 중지 (우아한 종료) |
| 18 | `proxy_status` | sync | 태스크 활성 상태 확인 |
| 19 | `check_all_api_keys` | sync | 모든 제공자 API 키 상태 |
| 20 | `update_active_provider` | sync | active_provider 저장 |
| 21 | `update_provider_api_key_env` | sync | provider api_key_env 저장 |
| 22 | `get_user_language` | sync | 저장된 언어 환경설정 가져오기 |
| 23 | `set_user_language` | sync | 언어 환경설정 저장 |
| 24 | `is_first_run` | sync | 첫 실행 확인 (user_prefs.json 존재 여부) |
| 25 | `openrouter_get_models` | async | OpenRouter 모델 카탈로그 가져오기/캐시 |
| 26 | `set_model_upstream` | sync | 게이트웨이 모델의 업스트림 모델 + thinking 설정 + 기능 플래그 저장 |
| 27 | `update_server_config` | sync | 서버 호스트/포트/CORS 설정 저장 |
| 28 | `update_normalize_model_identity` | sync | 응답 모델 ID 정규화 토글 저장 (config + 런타임 AtomicBool 업데이트) |
| 29 | `update_claude_code_auto_compact_global` | sync | 전역 Claude Code 컨텍스트 관리 전환 (enabled + trigger percent) |
| 30 | `update_claude_code_auto_compact_target` | sync | 제공자/프로필별 컨텍스트 모드 설정 (auto / manual / claude_default) + 수동 window tokens |
| 31 | `update_claude_code_context_settings` | sync | 전역 + 대상 컨텍스트 설정의 결합된 원자적 업데이트 |
| 32 | `resolve_claude_code_auto_compact` | sync | 유효 컨텍스트 설정 확인 (mode, window tokens, trigger percent, status) |
| 33 | `build_claude_code_launch_command` | sync | 전체 PowerShell Claude Code 실행 명령 생성 (게이트웨이 + 컨텍스트 환경 변수) |
| 34 | `fetch_ollama_models` | async | Discover local models from loopback `GET http://127.0.0.1:11434/api/tags` (2s bounded timeout) |
| 35 | `get_claude_code_config` | sync | Read Claude Code routing, auto_compact, and third_party_provider settings |
| 36 | `update_claude_code_third_party` | sync | Save Ollama Local configuration (models, thinking_modes, context_windows, show_on_dashboard) |
| 37 | `set_claude_code_active_route` | sync | Set Claude Code active route (`gateway` or `ollama`) |
| 38 | `get_pov_direct_status` | sync | Antigravity direct coding 규칙 상태, 해시, 메타데이터 읽기 |
| 39 | `preview_pov_direct_content` | sync | 생성된 `pov-direct.md` 내용 및 관리 블록 미리보기 |
| 40 | `apply_pov_direct_settings` | sync | 백업, 충돌 감지, 검증된 롤백과 함께 direct coding 규칙 원자적 저장 |
| 41 | `get_reviewer_policy` | sync | 활성 Reviewer 정책(`none / codex_only / codex_plus_deepseek`) 읽기 |
| 42 | `set_reviewer_policy` | sync | 활성 Reviewer 정책 설정 및 `~/.gemini/antigravity-ide/pov-reviewer-policy.json`에 저장 |
| 43 | `get_workflow_skills_policy_status` | sync | 워크플로 Skill 정책 준수 상태 및 세부정보 읽기 |
| 44 | `get_antigravity_global_rules_status` | sync | 전역 규칙 설치 상태, 해시 일치, 플랫폼 제거 지원(`can_remove`) 확인 |
| 45 | `install_antigravity_global_rule` | sync | 공식 포함 표준 전역 규칙 템플릿(`codex-cli.md` 또는 `deepseek-harness.md`) 설치 |
| 46 | `remove_antigravity_global_rule` | sync | SHA-256 검증과 함께 설치된 표준 템플릿 안전하게 제거 (Windows 전용) |
| 47 | `install_all_antigravity_mcp_commands` | sync | MCP 화면 전용 3개 MCP Skill(`pov-mcp-plan`, `pov-mcp-revise`, `pov-mcp-review`)만 일괄 설치 |

### 프록시 서버 (proxy.rs)

v0.3.0에서 Python에서 Rust (axum 0.7/reqwest)로 포팅됨.

#### 엔드포인트

| 메서드 | 경로 | 동작 |
|--------|------|------|
| GET | `/health` | 헬스 체크 |
| GET | `/v1/models` | 공개 모델 목록 (`visible: true`만) |
| POST | `/v1/messages` | 모델 확인 -> thinking 주입 -> 미디어 확인 -> 전달 (stream/non-stream) |
| POST | `/v1/messages/count_tokens` | 지원되는 경우 업스트림으로 전달 |

#### 모델 라우팅

각 제공자의 `models` 섹션을 사용하여 게이트웨이 모델 -> (제공자, 업스트림 모델)의 역방향 조회 테이블을 구축합니다. 모든 제공자가 동일한 게이트웨이 모델 이름을 사용하므로 충돌 시 `active_provider`가 우선합니다. 실제로 라우팅 테이블에는 활성 제공자의 모델만 들어갑니다.

#### API 키 검증 (v0.5.0부터)

1단계: 모델 라우팅 테이블 구축 (API 키 불필요)
2단계: 라우팅 테이블에서 참조하는 제공자의 API 키만 확인

#### Thinking 주입

구성 항목에 `thinking: "disabled"`가 있는 모델의 경우, 사용자가 thinking을 명시적으로 설정하지 않은 경우에만 `{"type": "disabled"}`를 주입합니다.

#### 응답 모델 정규화

`normalize_response_model_identity`가 활성화되면 프록시는 업스트림 응답의 `model` 필드를 다시 씁니다:

- **비스트리밍**: JSON 응답을 구문 분석하고 `model`을 Anthropic 정식 이름으로 다시 쓴 후 다시 직렬화합니다
- **스트리밍 (SSE)**: `message_start` 이벤트 프레임을 가로채고 바이트 범위 교체를 사용하여 `model`을 제자리에서 다시 써서 SSE 형식과 공백을 보존합니다
- **건너뛰는 이유**: `disabled` (토글 끔), `non_success_status` (200이 아닌 응답), `content_encoding_not_transformable` (gzip/brotli), `stream_error`, `stream_cancelled`
- **결정 로직**: 프로덕션 코드와 테스트 모두에서 사용되는 순수 함수 (`should_normalize_nonstream`, `nonstream_skip_reason`)

#### 미디어 확인 / 이미지 정화

모델별 `supports_vision` / `supports_video` 플래그가 동작을 결정합니다. 이미지를 수신하는 비전 미지원 모델의 경우 `non_vision_image_policy`가 적용됩니다:
- `replace` (기본값): 이미지 블록을 플레이스홀더 텍스트로 교체
- `drop`: 이미지 블록 제거 (내용이 비어 있으면 플레이스홀더 삽입)
- `reject`: 400 오류 반환

비디오 블록은 항상 400을 반환합니다. `non_vision_image_policy`는 `/health`를 통해 확인할 수 있습니다.

#### Claude Code 컨텍스트 관리

Claude Code 컨텍스트 제어는 두 개의 공식 환경 변수를 사용합니다:

```
CLAUDE_CODE_AUTO_COMPACT_WINDOW
CLAUDE_AUTOCOMPACT_PCT_OVERRIDE
```

리졸버 파이프라인:

1. 각 표준 라우트(claude-opus-5, claude-sonnet-5, claude-haiku-4-5)를 업스트림 모델로 확인합니다
2. `model_catalog.json`에서 각 업스트림 모델의 컨텍스트 용량을 조회합니다
3. 세 용량이 모두 알려져 있어야 합니다
4. 알려진 가장 작은 용량을 안전한 컨텍스트 창으로 사용합니다
5. 구성된 트리거 백분율을 적용합니다

모드: `auto` (알려진 가장 작은 용량), `manual` (`window_tokens`), `claude_default` (Claude Code 자체 기본값; 변수 미설정). 유효 상태는 `applied`, `disabled` 또는 `incomplete`입니다.

실행 명령은 게이트웨이 연결 변수와 컨텍스트 변수를 결합합니다:

```powershell
$env:ANTHROPIC_BASE_URL='http://127.0.0.1:4000'; $env:ANTHROPIC_AUTH_TOKEN='sk-local-gateway'; $env:CLAUDE_CODE_AUTO_COMPACT_WINDOW='262144'; $env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE='90'; claude
```

컨텍스트 제어가 적용되지 않으면 명령은 먼저 오래된 변수를 제거합니다:

```powershell
Remove-Item Env:CLAUDE_CODE_AUTO_COMPACT_WINDOW -ErrorAction SilentlyContinue;
Remove-Item Env:CLAUDE_AUTOCOMPACT_PCT_OVERRIDE -ErrorAction SilentlyContinue;
```

백분율 오버라이드는 압축을 더 일찍 실행할 뿐입니다. 압축을 Claude Code 기본값보다 늦추는 값은 무시될 수 있습니다. Poverello는 명령을 생성하고 복사만 합니다 — 실행하지는 않으며, 이는 특정 Claude Code 버전이 해당 변수를 존중한다는 것을 보장하지 않습니다 (최종 확인은 Claude Code 진단 또는 관찰된 압축 동작이 필요합니다).

### 다국어

`import.meta.glob` 자동 탐색이 가능한 언어별 파일 아키텍처:

```
gui/src/i18n/lang/
  en.ts      영어 (정규 — TranslationKey 타입 정의)
  ja.ts      일본어
  zh-CN.ts   중국어(간체)
  zh-TW.ts   중국어(번체)
  ko.ts      한국어
  fr.ts      프랑스어
  de.ts      독일어
  es.ts      스페인어
```

언어 추가: `en.ts`를 복사하고, 번역하고, 다시 빌드하세요. 코드 변경이 필요하지 않습니다.

### config.json 참조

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

각 제공자 또는 OpenRouter 프로필은 `claude_code: { "auto_compact": { "mode": "auto" } }`를 통해 기본 컨텍스트 모드를 설정할 수도 있습니다. 라우트의 유효 모드는 제공자/프로필 값이며, 전역 블록으로 대체됩니다. `resolve_claude_code_auto_compact`는 확인된 결과를 반환합니다.
