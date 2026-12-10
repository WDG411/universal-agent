# 通过 DashScope 排序接口对原问题与候选文本打分。返回项以输入候选位置为标识，供检索服务重新排列。

from __future__ import annotations  # 引入 annotations，供下文使用。

from dataclasses import dataclass  # 引入 dataclass，供下文使用。

import httpx  # 引入 httpx，供下文使用。

from app.core.logging import get_logger  # 获取结构化日志器。
from app.core.outbound_guard import create_safe_async_client

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RerankItem:  # 定义 RerankItem 的数据结构与行为。
    """单条重排打分结果"""

    index: int  # 声明index的类型约束。
    relevance_score: float  # 声明relevance_score的类型约束。


# 统一处理 OpenAI 兼容地址和实际重排接口所需的服务根地址。
def _resolve_dashscope_root(base_url: str) -> str:  # 统一处理 OpenAI 兼容地址和实际重排接口所需的服务根地址。
    """将兼容端点（.../compatible-mode/v1）还原为百炼原生服务根地址"""
    cleaned = base_url.strip().rstrip("/")  # rstrip 的结果，结果存入cleaned。
    if cleaned.endswith("/compatible-mode/v1"):  # 仅当条件成立时执行：endswith 的结果。
        cleaned = cleaned.removesuffix("/compatible-mode/v1")  # removesuffix 的结果，结果存入cleaned。
    return cleaned or "https://dashscope.aliyuncs.com"  # 返回cleaned或「https://dashscope.aliyun…」。


class DashScopeReranker:  # 定义 DashScopeReranker 的数据结构与行为。
    """百炼原生 Cross-Encoder 文本重排客户端（对应 gte-rerank-v2 等模型）"""

    def __init__(self, *, model_name: str, api_key: str, base_url: str) -> None:  # 初始化实例持有的依赖与内部状态。
        if not model_name or not api_key:  # 仅当条件成立时执行：未满足模型名称或未满足上游访问密钥。
            raise ValueError("初始化 DashScopeReranker 时必须显式提供 model_name 与 api_key")  # 抛出创建 ValueError 实例，交由上层处理。
        self.model_name = model_name  # 设置self.model_name。
        self.api_key = api_key  # 设置self.api_key。
        self.endpoint = f"{_resolve_dashscope_root(base_url)}/api/v1/services/rerank/text-rerank/text-rerank"  # 设置self.endpoint。
        self._client: httpx.AsyncClient | None = None  # 设置self._client并声明其类型。

    # 延迟建立异步 HTTP 客户端，后续重排请求复用连接。
    def _get_client(self) -> httpx.AsyncClient:  # 延迟建立异步 HTTP 客户端，后续重排请求复用连接。
        if self._client is None or self._client.is_closed:  # 仅当条件成立时执行：当前实例的 _client指向空值或当前实例的 _client的 is_closed。
            self._client = create_safe_async_client(timeout=20.0)  # 创建安全出站 AsyncClient 实例。
        return self._client  # 返回当前实例的 _client。

    # 关闭已初始化的排序 HTTP 客户端。
    async def aclose(self) -> None:  # 关闭已初始化的排序 HTTP 客户端。
        if self._client is not None and not self._client.is_closed:  # 仅当条件成立时执行：当前实例的 _client不指向空值且未满足当前实例的 _client的 is_closed。
            await self._client.aclose()  # 等待关闭异步资源完成。
        self._client = None  # 设置self._client。

    # 提交候选并将提供商响应转换为输入索引与相关性分值。
    async def rerank(  # 提交候选并将提供商响应转换为输入索引与相关性分值。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        query: str,  # 传入检索查询。
        documents: list[str],  # 接收参数 documents，类型由签名约束。
        top_n: int | None = None,  # 接收参数 top_n，类型由签名约束。
    ) -> list[RerankItem]:  # 使用list作为当前表达式的输入。
        """对候选文档列表执行 Cross-Encoder 相关性打分并按得分降序返回"""
        if not documents:  # 仅当条件成立时执行：未满足documents。
            return []  # 返回有序列表。

        resolved_top_n = min(top_n or len(documents), len(documents))  # min 的结果，结果存入resolved_top_n。
        payload = {  # 设置结构化载荷。
            "model": self.model_name,  # 将模型客户端加入当前映射。
            "input": {"query": query, "documents": documents},  # 将input加入当前映射。
            "parameters": {"top_n": resolved_top_n, "return_documents": False},  # 将parameters加入当前映射。
        }  # 结束当前键值映射。
        headers = {"Authorization": f"Bearer {self.api_key}"}  # 设置headers。

        client = self._get_client()  # _get_client 的结果，结果存入client。
        resp = await client.post(self.endpoint, headers=headers, json=payload)  # 等待post 的结果，结果存入resp。
        resp.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        data = resp.json()  # json 的结果，结果存入data。

        raw_results = (data.get("output") or {}).get("results") or []  # 设置raw_results。
        items = [  # 设置items。
            RerankItem(  # 使用RerankItem作为当前表达式的输入。
                index=int(item["index"]),  # 控制是否为该列创建索引。
                relevance_score=float(item["relevance_score"]),  # 为调用传入 relevance_score。
            )  # 结束 RerankItem 的参数列表。
            for item in raw_results  # 持续消费当前序列的元素。
        ]  # 结束参数声明，进入函数体。
        items.sort(key=lambda r: r.relevance_score, reverse=True)  # 调用 sort 处理当前值。
        return items  # 返回items。
