# 知识库、文档、解析和上游服务问题使用稳定错误码。状态与文案按对外协议映射。

from app.core.exceptions import ApplicationError, NotFoundError  # 引入供本文件共用的 ApplicationError、NotFoundError。


class KnowledgeBaseNotFoundError(NotFoundError):  # 定义 KnowledgeBaseNotFoundError 的数据结构与行为。
    """目标知识库不存在或无权访问（HTTP 404）"""

    code = "KNOWLEDGE_BASE_NOT_FOUND"  # 设置code。
    message = "目标知识库不存在"  # 设置消息正文。


class KnowledgeDocumentNotFoundError(NotFoundError):  # 定义 KnowledgeDocumentNotFoundError 的数据结构与行为。
    """目标文档不存在或无权访问（HTTP 404）"""

    code = "KNOWLEDGE_DOCUMENT_NOT_FOUND"  # 设置code。
    message = "目标知识库文档不存在"  # 设置消息正文。


class MinerUTokenMissingError(ApplicationError):  # 定义 MinerUTokenMissingError 的数据结构与行为。
    """未配置 MINERU_TOKEN 时尝试解析 PDF/Office/图片等富格式文档（HTTP 400）"""

    status_code = 400  # 设置HTTP 状态码。
    code = "MINERU_TOKEN_MISSING"  # 设置code。
    message = "尚未配置 MinerU Token，请前往「工作台设置 → 知识库」填写你自己的 Token 后再解析该格式文档"  # 设置消息正文。


class UnsupportedDocumentTypeError(ApplicationError):  # 定义 UnsupportedDocumentTypeError 的数据结构与行为。
    """上传了不支持的文档扩展名（HTTP 400）"""

    status_code = 400  # 设置HTTP 状态码。
    code = "UNSUPPORTED_DOCUMENT_TYPE"  # 设置code。
    message = "暂不支持该文档格式，请上传 Markdown / TXT / PDF / Office / 图片文档"  # 设置消息正文。


class DocumentParseError(ApplicationError):  # 定义 DocumentParseError 的数据结构与行为。
    """文档解析或 MinerU 提取失败（HTTP 502）"""

    status_code = 502  # 设置HTTP 状态码。
    code = "DOCUMENT_PARSE_ERROR"  # 设置code。
    message = "文档解析失败"  # 设置消息正文。
