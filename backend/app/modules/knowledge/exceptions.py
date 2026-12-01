# 知识库、文档、解析和上游服务问题使用稳定错误码。状态与文案按对外协议映射。

from app.core.exceptions import ApplicationError, NotFoundError


class KnowledgeBaseNotFoundError(NotFoundError):
    """目标知识库不存在或无权访问（HTTP 404）"""

    code = "KNOWLEDGE_BASE_NOT_FOUND"
    message = "目标知识库不存在"


class KnowledgeDocumentNotFoundError(NotFoundError):
    """目标文档不存在或无权访问（HTTP 404）"""

    code = "KNOWLEDGE_DOCUMENT_NOT_FOUND"
    message = "目标知识库文档不存在"


class MinerUTokenMissingError(ApplicationError):
    """未配置 MINERU_TOKEN 时尝试解析 PDF/Office/图片等富格式文档（HTTP 400）"""

    status_code = 400
    code = "MINERU_TOKEN_MISSING"
    message = "尚未在 .env 中配置 MINERU_TOKEN，无法使用 MinerU 解析该格式文档"


class UnsupportedDocumentTypeError(ApplicationError):
    """上传了不支持的文档扩展名（HTTP 400）"""

    status_code = 400
    code = "UNSUPPORTED_DOCUMENT_TYPE"
    message = "暂不支持该文档格式，请上传 Markdown / TXT / PDF / Office / 图片文档"


class DocumentParseError(ApplicationError):
    """文档解析或 MinerU 提取失败（HTTP 502）"""

    status_code = 502
    code = "DOCUMENT_PARSE_ERROR"
    message = "文档解析失败"
