from app.core.exceptions import NotFoundError


class KnowledgeBaseNotFoundError(NotFoundError):
    """目标知识库不存在或无权访问（HTTP 404）"""

    code = "KNOWLEDGE_BASE_NOT_FOUND"
    message = "目标知识库不存在"


class KnowledgeDocumentNotFoundError(NotFoundError):
    """目标文档不存在或无权访问（HTTP 404）"""

    code = "KNOWLEDGE_DOCUMENT_NOT_FOUND"
    message = "目标知识库文档不存在"
