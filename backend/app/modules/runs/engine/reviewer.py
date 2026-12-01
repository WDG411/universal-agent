# 对工作流输出进行审核。若需要修订，用内部消息指导重试，并清理草稿和审核提示。

from typing import Literal  # 引入 Literal，供下文使用。
from uuid import uuid4  # 生成独立的随机标识。

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, RemoveMessage, SystemMessage, ToolMessage  # 识别或构造模型消息，并识别或构造用户消息。
from langgraph.constants import END  # 引入 END，供下文使用。
from langgraph.runtime import Runtime  # 接收节点运行时注入的上下文。
from langgraph.types import Command  # 返回状态更新、图跳转或恢复指令。

from app.modules.runs.engine.prompts import REVIEWER_SYSTEM_PROMPT  # 引入 REVIEWER_SYSTEM_PROMPT，供下文使用。
from app.modules.runs.engine.router import find_latest_user_query  # 引入 find_latest_user_query，供下文使用。
from app.modules.runs.engine.schemas import ResponseBranch, ReviewDecision  # 引入供本文件共用的 ResponseBranch、ReviewDecision。
from app.modules.runs.engine.serialization import extract_message_text, is_internal_message  # 规范化消息的可见文本。
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState  # 引入供本文件共用的 AgentRuntimeContext、AgentState。
from app.modules.runs.engine.turn_timing import complete_turn_message  # 引入 complete_turn_message，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm import get_chat_model, get_role_model  # 按内部名称解析显式指定的模型，并解析职责绑定的对话模型。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


# 从本轮末尾寻找可审核的助手回复，用户消息划定本轮边界。
def _find_latest_assistant_reply(messages: list[BaseMessage]) -> AIMessage | None:  # 从本轮末尾寻找可审核的助手回复，用户消息划定本轮边界。
    """逆序提取本轮回复分支产出的候选消息"""
    for msg in reversed(messages):  # 逐项处理从末尾向前遍历中的 msg。
        if isinstance(msg, HumanMessage) and not is_internal_message(msg):  # 仅当条件成立时执行：isinstance 的结果且未满足is_internal_message 的结果。
            break  # 已取得所需结果，结束当前循环。
        if isinstance(msg, AIMessage) and not msg.tool_calls:  # 仅当条件成立时执行：isinstance 的结果且未满足msg的 tool_calls。
            return msg  # 返回msg。
    return None  # 返回空值。


class OutputReviewer:  # 审核候选答案，必要时将它退回同一分支。
    """审核两个回复分支的候选答案，最多退回原分支修订一次。"""

    def __init__(self, *, max_revisions: int = 1) -> None:  # 初始化实例持有的依赖与内部状态。
        self.max_revisions = max_revisions  # 设置self.max_revisions。

    # 提交通过状态与耗时，审核产生的内部消息在结束时清理。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    # 声明 _approve_command 入口，具体输入和返回值由签名约束。
    def _approve_command(messages: list[BaseMessage], feedback_msg_id: str, comment: str = "") -> Command[str]:
        cleanup: list[BaseMessage] = [RemoveMessage(id=feedback_msg_id)] if feedback_msg_id else []  # 设置cleanup并声明其类型。
        completed_turn = complete_turn_message(messages)  # complete_turn_message 的结果，结果存入completed_turn。
        if completed_turn is not None:  # 仅当条件成立时执行：completed_turn不指向空值。
            cleanup.append(completed_turn)  # 把当前项追加到末尾。
        update: dict[str, object] = {  # 设置update并声明其类型。
            "messages": cleanup,  # 将消息序列加入当前映射。
            "review_passed": True,  # 将review_passed加入当前映射。
            "review_feedback_msg_id": "",  # 将review_feedback_msg_id加入当前映射。
        }  # 结束当前键值映射。
        if comment:  # 仅当条件成立时执行：comment。
            update["review_comment"] = comment  # 设置update['review_comment']。
        return Command(update=update, goto=END)  # 返回创建 Command 实例。

    # 撤回已发布草稿，为原回复分支补充内部反馈，并以次数上限防止反复审核。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _retry_command(  # 声明 _retry_command 入口，具体输入和返回值由签名约束。
        *,  # 后续参数只能按名称传入。
        response_branch: ResponseBranch,  # 接收参数 response_branch，类型由签名约束。
        revision_count: int,  # 传入当前回答的修订次数。
        candidate_msg: AIMessage | None,  # 接收参数 candidate_msg，类型由签名约束。
        previous_feedback_id: str,  # 接收参数 previous_feedback_id，类型由签名约束。
        comment: str,  # 接收参数 comment，类型由签名约束。
        instruction: str,  # 接收参数 instruction，类型由签名约束。
    ) -> Command[ResponseBranch]:  # 使用Command作为当前表达式的输入。
        new_fb_id = f"internal_review_{uuid4().hex[:12]}"  # 设置new_fb_id。
        patch_messages: list[BaseMessage] = []  # 设置patch_messages并声明其类型。
        if candidate_msg and candidate_msg.id:  # 仅当条件成立时执行：candidate_msg且candidate_msg的 id。
            patch_messages.append(RemoveMessage(id=candidate_msg.id))  # 把当前项追加到末尾。
        if previous_feedback_id:  # 仅当条件成立时执行：previous_feedback_id。
            patch_messages.append(RemoveMessage(id=previous_feedback_id))  # 把当前项追加到末尾。

        patch_messages.append(  # 把当前项追加到末尾。
            HumanMessage(  # 使用HumanMessage作为当前表达式的输入。
                id=new_fb_id,  # 为调用传入 id。
                content=(  # 提供正文内容。
                    f"[系统审核修正要求] 你上一版草稿未通过质量审核，原因：{instruction}\n"  # 使用instruction作为当前表达式的输入。
                    "请直接面向用户重新输出一份完整、准确的最终回答，不要提及审核过程。"  # 结束该定义的文档字符串。
                ),  # 结束 HumanMessage 的参数列表。
                additional_kwargs={"internal": True},  # 为调用传入 additional_kwargs。
            )  # 结束 HumanMessage 的参数列表。
        )  # 结束参数声明，进入函数体。

        logger.warning(  # 记录需要排查的情况。
            "ReviewNode 审核未通过，退回原分支修订",  # 提供当前调用所需的文本或标识。
            response_branch=response_branch,  # 为调用传入 response_branch。
            next_revision=revision_count + 1,  # 为调用传入 next_revision。
            comment=comment,  # 为调用传入 comment。
            instruction=instruction,  # 为调用传入 instruction。
        )  # 结束参数声明，进入函数体。
        return Command(  # 返回创建 Command 实例。
            update={  # 为调用传入 update。
                "messages": patch_messages,  # 将消息序列加入当前映射。
                "revision_count": revision_count + 1,  # 将当前回答的修订次数加入当前映射。
                "review_passed": False,  # 将review_passed加入当前映射。
                "review_comment": comment,  # 将review_comment加入当前映射。
                "review_feedback_msg_id": new_fb_id,  # 将review_feedback_msg_id加入当前映射。
            },  # 结束当前键值映射。
            goto=response_branch,  # 为调用传入 goto。
        )  # 结束 Command 的参数列表。

    # 使用当前轮次指定的审核模型或默认角色。结构化输出统一转换为审核决定。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    async def _evaluate_reply(  # 声明异步 _evaluate_reply 入口，具体输入和返回值由签名约束。
        user_query: str,  # 接收参数 user_query，类型由签名约束。
        response_branch: ResponseBranch,  # 接收参数 response_branch，类型由签名约束。
        candidate_text: str,  # 接收参数 candidate_text，类型由签名约束。
        tool_context: list[str],  # 接收参数 tool_context，类型由签名约束。
        model_name: str | None = None,  # 传入模型名称。
    ) -> ReviewDecision:  # 使用ReviewDecision作为当前表达式的输入。
        """调用审核模型评估候选回答质量，异常时降级放行"""
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            chat_model = (  # 按当前条件为chat_model选择对应值。
                get_chat_model(model_name, with_fallback=False)  # 控制模型请求失败时是否允许改用备用模型。
                if model_name else get_role_model("reviewer", disable_streaming=True)  # 控制内部模型结果是否跳过流式输出。
            )  # 结束参数声明，进入函数体。
            model = chat_model.with_structured_output(ReviewDecision)  # 限制模型输出为指定数据结构，结果存入模型客户端。
            audit_prompt = (  # 设置audit_prompt。
                f"【用户问题】\n{user_query}\n\n"  # 使用user_query作为当前表达式的输入。
                f"【候选回复】\n{candidate_text}"  # 使用candidate_text作为当前表达式的输入。
            )  # 结束参数声明，进入函数体。
            if tool_context:  # 仅当条件成立时执行：tool_context。
                audit_prompt += "\n\n【本轮工具证据与用户补充】\n" + "\n\n".join(tool_context)  # 在原值基础上更新audit_prompt。
            verdict = await model.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入verdict。
                [  # 补充当前集合的这一项。
                    SystemMessage(content=REVIEWER_SYSTEM_PROMPT),  # 提供正文内容。
                    HumanMessage(content=audit_prompt),  # 提供正文内容。
                ],  # 结束当前集合。
                config={"tags": ["nostream"]},  # 提供执行配置。
            )  # 结束 model.ainvoke 的参数列表。
            if isinstance(verdict, ReviewDecision):  # 仅当条件成立时执行：isinstance 的结果。
                return verdict  # 返回verdict。
        except Exception:  # noqa: BLE001
            logger.warning("ReviewNode 调用异常，默认放行候选回复", response_branch=response_branch, exc_info=True)  # 记录需要排查的情况。

        return ReviewDecision(passed=True, comment="回复完整切题")  # 返回创建 ReviewDecision 实例。

    # 根据回复分支、候选正文与修订次数决定需要模型审核、重新生成或完成。
    # 根据回复分支、候选正文与修订次数决定需要模型审核、重新生成或完成。
    async def __call__(self, state: AgentState, runtime: Runtime[AgentRuntimeContext]) -> Command[Literal["chitchat", "normal", "__end__"]]:
        messages = state.get("messages") or []  # 设置消息序列。
        response_branch = state.get("response_branch", "normal")  # 查找指定键并允许按默认值处理缺失，结果存入response_branch。
        revision_count = int(state.get("revision_count") or 0)  # 转换为整数，结果存入当前回答的修订次数。
        feedback_msg_id = state.get("review_feedback_msg_id") or ""  # 设置内部审核反馈消息 ID。

        if revision_count >= self.max_revisions:  # 仅当条件成立时执行：当前回答的修订次数至少为当前实例的 max_revisions。
            logger.info(  # 记录关键运行进展。
                "ReviewNode 放行输出",  # 提供当前调用所需的文本或标识。
                response_branch=response_branch,  # 为调用传入 response_branch。
                revision_count=revision_count,  # 提供当前回答的修订次数。
            )  # 结束参数声明，进入函数体。
            return self._approve_command(messages, feedback_msg_id)  # 返回_approve_command 的结果。

        candidate_msg = _find_latest_assistant_reply(messages)  # _find_latest_assistant_reply 的结果，结果存入candidate_msg。
        candidate_text = extract_message_text(candidate_msg.content).strip() if candidate_msg else ""  # 按当前条件为candidate_text选择对应值。
        if not candidate_text:  # 仅当条件成立时执行：未满足candidate_text。
            return self._approve_command(messages, feedback_msg_id)  # 返回_approve_command 的结果。

        tool_context = []  # 设置tool_context。
        for msg in reversed(messages):  # 逐项处理从末尾向前遍历中的 msg。
            if isinstance(msg, HumanMessage) and not is_internal_message(msg):  # 仅当条件成立时执行：isinstance 的结果且未满足is_internal_message 的结果。
                break  # 已取得所需结果，结束当前循环。
            if isinstance(msg, ToolMessage) and msg.name in {"ask_human", "search_knowledge_base"}:  # 仅当条件成立时执行：isinstance 的结果且msg的 name属于去重集合。
                tool_context.append(f"{msg.name}: {extract_message_text(msg.content)}")  # 把当前项追加到末尾。

        verdict = await self._evaluate_reply(  # 等待_evaluate_reply 的结果，结果存入verdict。
            user_query=find_latest_user_query(messages),  # 为调用传入 user_query。
            response_branch=response_branch,  # 为调用传入 response_branch。
            candidate_text=candidate_text,  # 为调用传入 candidate_text。
            tool_context=tool_context[::-1],  # 为调用传入 tool_context。
            model_name=runtime.context.models.get("reviewer") if runtime.context else None,  # 提供模型名称。
        )  # 结束 self._evaluate_reply 的参数列表。
        if verdict.passed:  # 仅当条件成立时执行：verdict的 passed。
            logger.info(  # 记录关键运行进展。
                "ReviewNode 审核通过",  # 提供当前调用所需的文本或标识。
                response_branch=response_branch,  # 为调用传入 response_branch。
                revision_count=revision_count,  # 提供当前回答的修订次数。
                comment=verdict.comment,  # 为调用传入 comment。
            )  # 结束参数声明，进入函数体。
            return self._approve_command(messages, feedback_msg_id, comment=verdict.comment)  # 返回_approve_command 的结果。

        instruction = (  # 设置instruction。
            verdict.revision_instruction.strip()  # 使用verdict作为当前表达式的输入。
            or verdict.comment  # 以前述条件或该备选条件决定分支。
            or "请完整、准确地正面回答用户的全部问题。"  # 以前述条件或该备选条件决定分支。
        )  # 结束参数声明，进入函数体。
        return self._retry_command(  # 返回_retry_command 的结果。
            response_branch=response_branch,  # 为调用传入 response_branch。
            revision_count=revision_count,  # 提供当前回答的修订次数。
            candidate_msg=candidate_msg,  # 为调用传入 candidate_msg。
            previous_feedback_id=feedback_msg_id,  # 为调用传入 previous_feedback_id。
            comment=verdict.comment,  # 为调用传入 comment。
            instruction=instruction,  # 为调用传入 instruction。
        )  # 结束 self._retry_command 的参数列表。
