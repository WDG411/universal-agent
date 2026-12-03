# 根据检索策略保留原问题，可选用模型生成改写或子问题。原查询始终作为回退。

import asyncio  # 使用 Python 异步任务与事件循环。
from typing import Literal  # 引入 Literal，供下文使用。

from langchain_core.messages import HumanMessage, SystemMessage  # 识别或构造用户消息，并向模型传入系统行为约束。
from pydantic import BaseModel, Field  # 定义 Pydantic 数据对象，并声明模型字段的校验和默认值。

from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm import get_chat_model, get_role_model  # 按内部名称解析显式指定的模型，并解析职责绑定的对话模型。

QueryStrategy = Literal["single", "multi_query"]  # 设置QueryStrategy。
logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
_MAX_VARIANTS = 2  # 设置_MAX_VARIANTS。
_MAX_QUERY_LENGTH = 2000  # 设置_MAX_QUERY_LENGTH。
_EXPANSION_TIMEOUT_SECONDS = 3  # 设置_EXPANSION_TIMEOUT_SECONDS。
_PROMPT = (  # 保存 _PROMPT 使用的原始文本模板。
    "为知识库检索生成最多两条补充查询。简单问题可补充术语或缩写的等价表达，"  # 附加这行文字到当前模板或固定值。
    "复合问题可拆成独立子问题。保留专有名词、否定条件和范围约束。"  # 附加这行文字到当前模板或固定值。
    "仅输出查询，不回答问题，不引入原问题没有的事实；没有有价值的补充时返回空数组。"  # 附加这行文字到当前模板或固定值。
)  # 结束当前多行表达式。


class QueryExpansion(BaseModel):  # 定义 QueryExpansion 的数据结构与行为。
    queries: list[str] = Field(description="最多两条检索改写或子问题")  # 为queries声明字段约束、默认值或环境别名。


# 限制模型等待时间、查询条数和字符数。清除空项与重复项，同时保留原始查询在首位。
async def build_retrieval_queries(  # 限制模型等待时间、查询条数和字符数。清除空项与重复项，同时保留原始查询在首位。
    query: str, strategy: QueryStrategy, *, user_id: int, model_name: str | None = None,  # 传入检索查询。
) -> list[str]:  # 使用str作为当前表达式的输入。
    queries = [query]  # 设置queries。
    if strategy == "single":  # 仅当条件成立时执行：strategy等于「single」。
        return queries  # 返回queries。

    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        async with asyncio.timeout(_EXPANSION_TIMEOUT_SECONDS):  # 在受控上下文中timeout 的结果，退出时自动清理。
            model = (  # 限制模型输出为指定数据结构，结果存入模型客户端。
                get_chat_model(model_name, user_id=user_id, with_fallback=False)  # 控制模型请求失败时是否允许改用备用模型。
                if model_name else get_role_model("query_expansion", user_id=user_id, disable_streaming=True)  # 控制内部模型结果是否跳过流式输出。
            ).with_structured_output(QueryExpansion)  # 使用QueryExpansion作为当前表达式的输入。
            result = await model.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入result。
                [SystemMessage(content=_PROMPT), HumanMessage(content=query)],  # 提供正文内容。
                config={"tags": ["nostream"]},  # 提供执行配置。
            )  # 结束 model.ainvoke 的参数列表。
    except Exception:  # 捕获Exception并进入恢复或响应处理。
        logger.warning("查询扩展失败，继续检索原始查询", exc_info=True)  # 记录需要排查的情况。
        return queries  # 返回queries。

    if not isinstance(result, QueryExpansion):  # 仅当条件成立时执行：未满足isinstance 的结果。
        return queries  # 返回queries。

    seen = {" ".join(query.split()).casefold()}  # 设置seen。
    for variant in result.queries:  # 逐项处理result的 queries中的 variant。
        normalized = " ".join(variant.split())  # 用指定分隔符拼接内容，结果存入normalized。
        key = normalized.casefold()  # casefold 的结果，结果存入key。
        if not key or key in seen or len(normalized) > _MAX_QUERY_LENGTH:  # 仅当条件成立时执行：未满足key或key属于seen或统计元素数量大于_MAX_QUERY_LENGTH。
            continue  # 结束当前项的处理并检查下一项。
        queries.append(normalized)  # 把当前项追加到末尾。
        seen.add(key)  # 把当前对象纳入会话或集合。
        if len(queries) == _MAX_VARIANTS + 1:  # 仅当条件成立时执行：统计元素数量等于按运算规则计算的值。
            break  # 已取得所需结果，结束当前循环。
    return queries  # 返回queries。
