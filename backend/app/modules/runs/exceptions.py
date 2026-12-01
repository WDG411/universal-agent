# 描述开流前的失败场景。归属与状态校验失败时，HTTP 层仍能返回完整的 404 或 409 JSON。

# 导入全局 409 冲突与 404 未找到异常基类
from app.core.exceptions import ConflictError, NotFoundError


class AgentNotFoundError(NotFoundError):
    """指定的 agent_id 未在 AgentRegistry 中注册（HTTP 404）"""

    # 业务错误码
    code = "AGENT_NOT_FOUND"
    # 面向用户的中文提示
    message = "指定的 Agent 不存在"


class ThreadBusyError(ConflictError):
    """同一会话已有正在执行的流式任务，禁止并发写同一 thread_id 的 Checkpoint（HTTP 409）"""

    # 业务错误码
    code = "THREAD_BUSY"
    # 面向用户的中文提示
    message = "当前会话正在生成中，请等待完成或先中止后再发送"


class ThreadInterruptedError(ConflictError):
    """会话存在未决 HITL 中断项，禁止绕过审批直接调用 /api/chat/stream（HTTP 409）"""

    # 业务错误码
    code = "THREAD_INTERRUPTED"
    # 面向用户的中文提示
    message = "当前会话存在待处理的人工确认项，请先通过恢复接口处理"


class NoPendingInterruptError(ConflictError):
    """调用 /api/chat/resume 时该会话并不处于中断挂起态（HTTP 409）"""

    # 业务错误码
    code = "NO_PENDING_INTERRUPT"
    # 面向用户的中文提示
    message = "当前会话没有处于挂起状态的中断项"


class InterruptMismatchError(ConflictError):
    """提交的 interrupt_id 与当前挂起项不一致，防止重复提交或旧卡片误触发（HTTP 409）"""

    # 业务错误码
    code = "INTERRUPT_MISMATCH"
    # 面向用户的中文提示
    message = "提交的中断标识与当前挂起项不匹配"
