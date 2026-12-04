"""将入库子块映射到既有 Milvus 集合。"""

from uuid import UUID

from langchain_core.documents import Document

from app.infra.llm import model_registry
from app.infra.milvus import MilvusChildStore, get_embedding_store

from .strategies import ChildChunk, VectorIndex


class MilvusVectorIndex:
    def __init__(self, store: MilvusChildStore) -> None:
        self._store = store

    async def clear_document(self, doc_id: UUID) -> None:
        await self._store.delete_by_expr(f'doc_id == "{doc_id}"')

    async def write(self, children: list[ChildChunk]) -> None:
        await self._store.add_documents([
            Document(
                page_content=child.content,
                metadata={
                    "user_id": int(child.user_id),
                    "kb_id": str(child.kb_id),
                    "doc_id": str(child.doc_id),
                    "parent_id": str(child.parent_id),
                },
            )
            for child in children
        ])


async def open_vector_index(model_name: str, catalog_id: UUID, user_id: int) -> VectorIndex | None:
    # 使用同一份目录快照核对代际并打开集合，避免目录刷新时混用跨代配置。
    catalog = model_registry.for_user(user_id)
    if catalog.embedding_index_key(model_name) != str(catalog_id):
        return None
    return MilvusVectorIndex(await get_embedding_store(model_name, catalog=catalog))


def adapt_document_parser(parser):
    """在装配边界将不接收 mineru_token 的旧解析函数适配为标准 DocumentParser 协议。"""
    import inspect
    params = inspect.signature(parser).parameters
    accepts_token = "mineru_token" in params or any(
        param.kind == inspect.Parameter.VAR_KEYWORD for param in params.values()
    )
    if accepts_token:
        return parser

    async def _wrapped(file_path, *, checkpoint, mineru_token=None):
        return await parser(file_path, checkpoint=checkpoint)

    return _wrapped
