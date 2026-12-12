# 知识库模块拥有文档上传、配置、入库、检索与来源定位。Agent 通过明确的检索协议调用它。

from .model_reference_guard import register_knowledge_model_hooks

# 在知识库模块加载时向 models 目录注册引用守卫与向量代际重建钩子（单向依赖：knowledge -> models）。
register_knowledge_model_hooks()
