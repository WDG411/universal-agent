# 单一领域文档布局

探索代码前，优先查阅本仓的 [`AGENTS.md`](../../AGENTS.md) 与 [`android/README.md`](../../android/README.md)；涉及服务端接口、实时语音协议或 PSTN 代打电话设计时，以 `agent-react` 主仓的 `docs/architecture.md`、`docs/voice/*` 为唯一真相源。

在工单、设计、诊断和测试命名中沿用上述文档与代码中的既有领域术语（如 `CallSessionFsm`、`VoiceTurnGate`、`PstnSetupDraft`、`AppMessageHost`、`FlFormSheet`、`FlConfirmDialog`）。

如果拟议变更与现有架构约束（例如单向依赖 `ui -> (data/repository, voice) -> core`、服务端权威 `VadState`、代打电话默认旁听与 App 内直接接管并屏蔽底层硬件细节）存在冲突，须在方案中明确指出并说明理由。
