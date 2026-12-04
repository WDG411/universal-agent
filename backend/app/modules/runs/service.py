# 对话应用服务负责命令校验、执行权、首轮标题和执行记录。LangGraph 对象与 SSE 编码分别位于引擎和 HTTP 层。

from collections.abc import AsyncGenerator  # 引入 AsyncGenerator，供下文使用。
from contextlib import aclosing, asynccontextmanager  # 将异步生成器用作资源上下文。
from uuid import UUID, uuid4  # 使用贯穿 API、数据库和检查点的标准标识类型，并生成独立的随机标识。

from anyio import move_on_after  # 引入 move_on_after，供下文使用。

from app.common.knowledge import KnowledgeLookup  # 引入 KnowledgeLookup，供下文使用。
from app.core.exceptions import ApplicationError, ConflictError  # 引入供本文件共用的 ApplicationError、ConflictError。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm.roles import list_model_role_options  # 引入 list_model_role_options，供下文使用。
from app.modules.conversations.models import ChatThread  # 引入 ChatThread，供下文使用。
from app.modules.conversations.service import ChatThreadService  # 引入 ChatThreadService，供下文使用。
from app.modules.models.service import get_user_catalog
from app.infra.llm.registry import ModelNotFoundError, ModelRegistry
from app.modules.knowledge.retrieval.repository import ParentChunkRepository  # 引入 ParentChunkRepository，供下文使用。

from .concurrency import RunGate  # 创建会话执行权守卫。
from .engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from .engine.state import AgentRuntimeContext  # 引入 AgentRuntimeContext，供下文使用。
from .events import RunEvent  # 引入 RunEvent，供下文使用。
from .exceptions import (  # 从 .exceptions 引入下面这组依赖。
    InterruptMismatchError,  # 补全当前多行表达式的组成项。
    NoPendingInterruptError,  # 补全当前多行表达式的组成项。
    ThreadInterruptedError,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。
from .schemas import ChatResumeRequest, ChatStreamRequest  # 引入供本文件共用的 ChatResumeRequest、ChatStreamRequest。
from .repository import RunAttemptRepository, RunAttemptStatus  # 创建运行尝试仓储。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


class ChatService:  # 定义 ChatService 的数据结构与行为。
    """校验执行请求，持有会话执行权，并流式发布对话事件。"""

    def __init__(  # 初始化实例持有的依赖与内部状态。
        self,  # 由 Python 传入当前实例。
        thread_service: ChatThreadService,  # 接收参数 thread_service，类型由签名约束。
        execution: RunExecution,  # 接收参数 execution，类型由签名约束。
        gate: RunGate,  # 接收参数 gate，类型由签名约束。
        knowledge_lookup: KnowledgeLookup | None = None,  # 传入运行时注入的知识库查询能力。
        attempts: RunAttemptRepository | None = None,  # 接收参数 attempts，类型由签名约束。
    ) -> None:  # 使用固定值明确本项参数。
        self.thread_service = thread_service  # 设置self.thread_service。
        # 发送、继续和诊断均共享统一图实例。内部工作流由模型分类选择。
        self.execution = execution  # 设置self.execution。
        self.gate = gate  # 设置self.gate。
        self.knowledge_lookup = knowledge_lookup  # 设置self.knowledge_lookup。
        self.attempts = attempts  # 设置self.attempts。

    # 模型目录决定每种职责允许的模型。向量模型覆盖还必须与挂载知识库使用的索引兼容。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    async def _validate_model_selections(user_id: int, request: ChatStreamRequest, catalog: ModelRegistry) -> None:  # 声明异步 _validate_model_selections 入口，具体输入和返回值由签名约束。
        if not request.models:  # 仅当条件成立时执行：未满足当前请求的 models。
            return  # 提前退出本步骤并保留既有结果。
        options = {item.role: item.models for item in list_model_role_options(catalog)}  # 设置options。
        for role, model in request.models.items():  # 逐项处理items 的结果中的 有序元组。
            if model not in options[role]:  # 仅当条件成立时执行：模型客户端不在options中指定的项。
                raise ApplicationError(  # 抛出创建 ApplicationError 实例，交由上层处理。
                    f"模型 {model!r} 不适用于职责 {role}", code="INVALID_ROLE_MODEL", status_code=422,  # 提供HTTP 状态码。
                )  # 结束 ApplicationError 的参数列表。
        embedding = request.models.get("embedding")  # 查找指定键并允许按默认值处理缺失，结果存入embedding。
        if embedding and request.kb_ids:  # 仅当条件成立时执行：embedding且知识库 ID 列表。
            indexes = await ParentChunkRepository.fetch_scoped_configs(user_id, request.kb_ids)  # 等待读取 scoped_configs，结果存入indexes。
            if any(index.embedding_model != embedding for index in indexes):  # 仅当条件成立时执行：any 的结果。
                raise ConflictError(  # 抛出创建 ConflictError 实例，交由上层处理。
                    "所选向量模型与挂载知识库的索引不兼容", code="EMBEDDING_INDEX_CONFLICT",  # 为调用传入 code。
                )  # 结束 ConflictError 的参数列表。

    # 先确认会话归属并预留执行权，再读取检查点。这样并发请求不会基于同一份挂起状态同时恢复。
    @asynccontextmanager  # 将异步生成器用作资源上下文。
    async def prepare_run(  # 声明异步 prepare_run 入口，具体输入和返回值由签名约束。
        self, user_id: int, request: ChatStreamRequest | ChatResumeRequest,  # 传入当前实例。
    ) -> AsyncGenerator[tuple[RunExecution, ChatThread, ChatStreamRequest | ChatResumeRequest], None]:  # 使用固定值明确本项参数。
        """在开流前校验状态，由请求生命周期持有会话执行权。"""
        # 先检查会话所有权，避免读取另一账号的持久化历史或当前任务状态。
        thread = await self.thread_service.require_owned(user_id, request.thread_id)  # 等待require_owned 的结果，结果存入会话记录。
        # 执行版本由服务端装配，客户端命令只携带用户输入及获准覆盖的模型。
        execution = self.execution  # 设置execution。
        async with self.gate.reserve(thread.id):  # 在受控上下文中reserve 的结果，退出时自动清理。
            checkpoint = await execution.checkpoint(thread.id)  # 等待checkpoint 的结果，结果存入checkpoint。
            # 以 LangGraph 持久快照为恢复依据。关闭前端连接也可能留有等待节点。
            pending = checkpoint.pending_interrupt  # 设置尚未处理的中断。
            if isinstance(request, ChatResumeRequest):  # 仅当条件成立时执行：isinstance 的结果。
                if pending is None:  # 仅当条件成立时执行：尚未处理的中断指向空值。
                    raise NoPendingInterruptError()  # 抛出创建 NoPendingInterruptError 实例，交由上层处理。
                # 拒绝已失效的旧卡片，防止恢复到与用户选择无关的中断。
                if pending.interrupt_id != request.interrupt_id:  # 仅当条件成立时执行：待恢复中断 ID不同于待恢复中断 ID。
                    raise InterruptMismatchError()  # 抛出创建 InterruptMismatchError 实例，交由上层处理。
                # 读取新轮次保存的挂载和覆盖项。恢复请求没有可修改这些值的公开字段。
                request._run_context = checkpoint.original_context
                await get_user_catalog(user_id)
            elif pending is not None:  # 仅当条件成立时执行：尚未处理的中断不指向空值。
                raise ThreadInterruptedError()  # 抛出创建 ThreadInterruptedError 实例，交由上层处理。
            else:  # 处理前述条件未命中的分支。
                catalog = await get_user_catalog(user_id)
                await self._validate_model_selections(user_id, request, catalog)
                available = catalog.list_models()
                for role in ("router", "chitchat", "normal", "reviewer"):
                    try:
                        selected = request.models.get(role) or catalog.resolve_role(role)
                    except ModelNotFoundError:
                        selected = None
                    if selected not in available:
                        raise ApplicationError("请在模型控制台设置对话默认模型", code="MODEL_ROLE_UNAVAILABLE", status_code=422)  # 等待_validate_model_selections 的结果完成。

            # 在长流开启前用短事务刷新侧栏排序，不把业务连接留给后续推理。
            await self.thread_service.touch_thread(thread)  # 等待touch_thread 的结果完成。
            yield execution, thread, request  # 向上游逐条交付产生的数据或事件。

    # 为一次发送或恢复创建执行尝试。正常结束取 done 的状态，连接提前退出时以取消作为默认收尾。
    async def stream_run(  # 为一次发送或恢复创建执行尝试。正常结束取 done 的状态，连接提前退出时以取消作为默认收尾。
        self,  # 由 Python 传入当前实例。
        execution: RunExecution,  # 接收参数 execution，类型由签名约束。
        thread: ChatThread,  # 传入会话记录。
        request: ChatStreamRequest | ChatResumeRequest,  # 传入当前请求。
    ) -> AsyncGenerator[RunEvent, None]:  # 使用固定值明确本项参数。
        # 每次发送和恢复单独关联一条执行尝试，轮次耗时由图状态记录。
        run_id = uuid4()  # 生成独立的随机标识，结果存入执行尝试 ID。
        status: RunAttemptStatus = "cancelled"  # 设置当前状态并声明其类型。
        # 在异常或中止情况下也尝试补写终态。成功写过一次时无需重复。
        recorded = False  # 设置recorded。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            if self.attempts is not None:  # 仅当条件成立时执行：当前实例的 attempts不指向空值。
                await self.attempts.start(  # 等待start 的结果完成。
                    run_id, thread.id, graph_version=execution.graph_version,  # 提供执行图版本。
                    operation="resume" if isinstance(request, ChatResumeRequest) else "start",  # 为调用传入 operation。
                )  # 结束 self.attempts.start 的参数列表。
            async with aclosing(self._stream_events(run_id.hex, execution, thread, request)) as events:  # 在受控上下文中aclosing 的结果，退出时自动清理。
                async for event in events:  # 逐项处理events中的 event。
                    if event.event == "done":  # 仅当条件成立时执行：event的 event等于「done」。
                        status = event.data["status"]  # 设置当前状态。
                        recorded = await self._finish_attempt(run_id, status)  # 等待_finish_attempt 的结果，结果存入recorded。
                    yield event  # 向上游逐条交付产生的数据或事件。
        except Exception:  # 捕获Exception并进入恢复或响应处理。
            status = "error"  # 设置当前状态。
            raise  # 保留原异常与调用栈继续向外传播。
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            if not recorded:  # 仅当条件成立时执行：未满足recorded。
                await self._finish_attempt(run_id, status)  # 等待_finish_attempt 的结果完成。

    # 在有限时间的屏蔽取消区间里写回终态，避免断连直接打断清理；超时保留日志定位。
    async def _finish_attempt(self, run_id: UUID, status: RunAttemptStatus) -> bool:  # 在有限时间的屏蔽取消区间里写回终态，避免断连直接打断清理；超时保留日志定位。
        if self.attempts is None:  # 仅当条件成立时执行：当前实例的 attempts指向空值。
            return True  # 返回真。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            # 客户端断开会取消当前请求；屏蔽短时间取消以允许保存收尾状态。
            with move_on_after(3, shield=True) as deadline:  # 在受控上下文中move_on_after 的结果，退出时自动清理。
                await self.attempts.finish(run_id, status)  # 等待finish 的结果完成。
            if not deadline.cancel_called:  # 仅当条件成立时执行：未满足deadline的 cancel_called。
                return True  # 返回真。
            logger.warning("保存对话执行终态超时", run_id=str(run_id))  # 记录需要排查的情况。
        except Exception:  # 捕获Exception并进入恢复或响应处理。
            logger.warning("保存对话执行终态失败", run_id=str(run_id), exc_info=True)  # 记录需要排查的情况。
        return False  # 返回假。

    # 组装当轮运行上下文，并把标题事件合并进同一个公开事件序列。
    async def _stream_events(  # 组装当轮运行上下文，并把标题事件合并进同一个公开事件序列。
        self,  # 由 Python 传入当前实例。
        run_id: str,  # 传入执行尝试 ID。
        execution: RunExecution,  # 接收参数 execution，类型由签名约束。
        thread: ChatThread,  # 传入会话记录。
        request: ChatStreamRequest | ChatResumeRequest,  # 传入当前请求。
    ) -> AsyncGenerator[RunEvent, None]:  # 使用固定值明确本项参数。
        # 发送时由意图节点判断标题，恢复只继续原轮次的工具与回复步骤。
        is_new_message = isinstance(request, ChatStreamRequest)  # isinstance 的结果，结果存入is_new_message。
        events = execution.events(  # events 的结果，结果存入events。
            message=request.message if is_new_message else None,  # 提供消息正文。
            resume=None if is_new_message else (request.interrupt_id, request.decision),  # 提供用于继续执行的人工决定。
            context=AgentRuntimeContext(  # 提供运行上下文。
                user_id=thread.user_id,  # 提供账户 ID。
                kb_ids=tuple(str(kid) for kid in request.kb_ids),  # 提供知识库 ID 列表。
                models=request.models,  # 为调用传入 models。
                default_models=None if is_new_message else request.default_models,
                knowledge_lookup=self.knowledge_lookup,  # 提供运行时注入的知识库查询能力。
                needs_title=is_new_message and thread.title_source == "default",  # 提供是否需要自动命名会话。
            ),  # 结束 AgentRuntimeContext 的参数列表。
            run_id=run_id,  # 提供执行尝试 ID。
            thread_id=thread.id,  # 提供会话 ID。
        )  # 结束 execution.events 的参数列表。
        async with aclosing(events):  # 在受控上下文中aclosing 的结果，退出时自动清理。
            async for event in events:  # 逐项处理events中的 event。
                if event.event == "thread_title":  # 仅当条件成立时执行：event的 event等于「thread_title」。
                    # 原子条件写入保护流式执行期间用户提交的手动标题。
                    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                        applied = await self.thread_service.apply_auto_title(  # 等待apply_auto_title 的结果，结果存入applied。
                            thread.user_id, thread.id, event.data["title"],  # 使用event作为当前表达式的输入。
                        )  # 结束 self.thread_service.apply_auto_title 的参数列表。
                    except Exception:  # 捕获Exception并进入恢复或响应处理。
                        logger.warning("会话自动命名写入失败", thread_id=str(thread.id), exc_info=True)  # 记录需要排查的情况。
                        continue  # 结束当前项的处理并检查下一项。
                    if not applied:  # 仅当条件成立时执行：未满足applied。
                        continue  # 结束当前项的处理并检查下一项。
                yield event  # 向上游逐条交付产生的数据或事件。
