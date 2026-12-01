# 约束查询与入库使用同一个向量空间。确定索引模型时首先读取真正用于建库的标记。

from collections.abc import Mapping
from typing import Any

from app.infra.llm.roles import legacy_embedding_model

EMBEDDING_INDEX_MODEL = "embedding_index_model"


# 旧文档可能没有索引标记，回退到历史集合绑定而非用户界面里未实际落地的请求值。
def indexed_embedding_model(config: Mapping[str, Any]) -> str:
    # 旧配置可以包含未实际用于入库的 embedding_model，旧向量以集合绑定为准。
    model = config.get(EMBEDDING_INDEX_MODEL)
    return model if isinstance(model, str) and model else legacy_embedding_model()
