from collections.abc import Mapping
from typing import Any

from app.infra.llm.roles import legacy_embedding_model

EMBEDDING_INDEX_MODEL = "embedding_index_model"


def indexed_embedding_model(config: Mapping[str, Any]) -> str:
    # 旧配置可以包含未实际用于入库的 embedding_model，旧向量以集合绑定为准。
    model = config.get(EMBEDDING_INDEX_MODEL)
    return model if isinstance(model, str) and model else legacy_embedding_model()
