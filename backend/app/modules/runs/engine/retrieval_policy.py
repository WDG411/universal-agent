# 用显式检索和拒绝检索表达判断强制工具调用。一般是否使用资料由模型决定。

import re  # 用正则匹配文本结构。

_DECLINE_RETRIEVAL = re.compile(  # 编译图并配置持久化，结果存入_DECLINE_RETRIEVAL。
    r"(?:不要|不用|无需|禁止|跳过|不使用|不调用|不想让(?:你)?|别)"
    r"[^，。！？；;,\n]{0,16}(?:rag(?![a-z0-9_])|检索|知识库)"
    r"|\b(?:do\s+not|don['’]t|never|skip|without|avoid)\b"
    r"[^,.!?;\n]{0,48}\b(?:rag|knowledge\s+base)\b",
    re.IGNORECASE,  # 使用re作为当前表达式的输入。
)  # 结束 re.compile 的参数列表。
_REQUEST_RETRIEVAL = re.compile(  # 编译图并配置持久化，结果存入_REQUEST_RETRIEVAL。
    r"(?:使用|调用|尝试|执行|用|走)\s*rag(?![a-z0-9_])"  # 附加这行文字到当前模板或固定值。
    r"|(?:检索|查阅|查找|搜索|查一下|查一查)(?:[^，。！？\n]{0,12})(?:知识库|资料|文档)"
    r"|(?:从|在)[^，。！？；\n]{0,8}知识库(?:中|里)?[^，。！？；\n]{0,6}(?:查询|检索|查找|搜索)"
    r"|(?:基于|依据|参考)(?:[^，。！？\n]{0,12})(?:知识库|已上传的?资料|已上传的?文档)"  # 附加这行文字到当前模板或固定值。
    r"|\b(?:use|run|try)\s+(?:the\s+)?rag(?![a-z0-9_])"
    r"|(?:^|[.!?;\n])\s*(?:please\s+|(?:can|could|would)\s+you\s+)?"
    r"(?:search|query|look in)\s+(?:(?:the|my|our)\s+)?knowledge base\b",
    re.IGNORECASE,  # 使用re作为当前表达式的输入。
)  # 结束 re.compile 的参数列表。


# 同时检测请求和拒绝表达。用户明确拒绝时，不触发强制检索。
def explicitly_requests_retrieval(text: str) -> bool:  # 同时检测请求和拒绝表达。用户明确拒绝时，不触发强制检索。
    """识别显式检索指令，一般问题仍由正常分支的模型自主选择工具。"""
    return bool(_REQUEST_RETRIEVAL.search(text) and not _DECLINE_RETRIEVAL.search(text))  # 返回bool 的结果。
