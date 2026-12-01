# 定义 Agent 所需的最小检索协议。执行引擎依赖这组类型，可用真实知识库或测试替身满足它。

from collections.abc import Sequence  # 引入 Sequence，供下文使用。
from dataclasses import dataclass  # 引入 dataclass，供下文使用。
from typing import Protocol, runtime_checkable  # 引入供本文件共用的 Protocol、runtime_checkable。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。


# 单条父块证据的标准形状，包含文件、库、文档与章节归属，便于构造可追溯的来源。
@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RetrievedChunk:  # 定义 RetrievedChunk 的数据结构与行为。
    parent_id: UUID  # 声明父块 ID的类型约束。
    kb_id: UUID  # 声明知识库 ID的类型约束。
    doc_id: UUID  # 声明文档 ID的类型约束。
    file_name: str  # 声明用户原始文件名的类型约束。
    section_path: list[str]  # 声明章节层级的类型约束。
    content: str  # 声明正文内容的类型约束。
    score: float  # 声明相关性分数的类型约束。


# 调用方必须显式传递用户范围与当轮模型覆盖，返回值由工具转换为模型上下文和引用数据。
@runtime_checkable  # 由 runtime_checkable 为下方定义注册运行行为。
class KnowledgeLookup(Protocol):  # 定义 KnowledgeLookup 的数据结构与行为。
    async def __call__(  # 提供实例作为可调用组件的入口。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        user_id: int,  # 传入账户 ID。
        query: str,  # 传入检索查询。
        kb_ids: Sequence[UUID] | None,  # 传入知识库 ID 列表。
        top_k: int | None,  # 传入最多返回的命中数。
        embedding_model: str | None,  # 传入索引向量模型。
        rerank_model: str | None,  # 传入重排模型。
        query_model: str | None,  # 传入查询扩展模型。
    ) -> Sequence[RetrievedChunk]: ...  # 使用固定值明确本项参数。
