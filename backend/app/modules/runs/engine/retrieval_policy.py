# 用显式检索和拒绝检索表达判断强制工具调用。一般是否使用资料由模型决定。

import re

_DECLINE_RETRIEVAL = re.compile(
    r"(?:不要|不用|无需|禁止|跳过|不使用|不调用)[^，。！？\n]{0,6}(?:rag(?![a-z0-9_])|检索|知识库)",
    re.IGNORECASE,
)
_REQUEST_RETRIEVAL = re.compile(
    r"(?:使用|调用|尝试|执行|用|走)\s*rag(?![a-z0-9_])"
    r"|(?:检索|查阅|查找|搜索)(?:[^，。！？\n]{0,12})(?:知识库|资料|文档)"
    r"|(?:基于|依据|参考)(?:[^，。！？\n]{0,12})(?:知识库|已上传的?资料|已上传的?文档)"
    r"|\b(?:use|run|try)\s+(?:the\s+)?rag(?![a-z0-9_])",
    re.IGNORECASE,
)


# 同时检测请求和拒绝表达。用户明确拒绝时，不触发强制检索。
def explicitly_requests_retrieval(text: str) -> bool:
    """识别显式检索指令，一般问题仍由工作流模型自主选择工具。"""
    return bool(_REQUEST_RETRIEVAL.search(text) and not _DECLINE_RETRIEVAL.search(text))
