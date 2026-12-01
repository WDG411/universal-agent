# 单文档分块建议与参数校验。只读取本地结构统计，将元数据与已保存的默认值发送给专用模型。

import asyncio
import json
from pathlib import Path
import re
from typing import Annotated, Literal, Self

from langchain_core.messages import HumanMessage, SystemMessage
from pydantic import BaseModel, ConfigDict, Field, StringConstraints, model_validator
from pypdf import PdfReader

from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.llm import get_role_model

logger = get_logger(__name__)
ChunkStrategy = Literal["parent_child_markdown", "recursive_character"]
ChunkSize = Annotated[int, Field(ge=128, le=2000)]
ChunkOverlap = Annotated[int, Field(ge=0, le=500)]
_TEXT_SAMPLE_BYTES = 64 * 1024
_RECOMMENDATION_TIMEOUT_SECONDS = 25
_HEADING = re.compile(r"^#{1,6}[ \t]+\S", flags=re.MULTILINE)
_PROMPT = (
    "为知识库文档推荐分块参数。输入只有文件元数据、样本结构统计和当前默认参数。"
    "parent_child_markdown 按 Markdown 标题分父块，再递归切子块，适合章节结构清楚的文档；"
    "recursive_character 适合缺少稳定层级的文本。子块长度以字符计，范围 128 到 2000。"
    "重叠范围 0 到 500，必须小于子块长度。文件较大不代表应增大每个切片。"
    "信息不足时推荐默认参数。仅依据给定统计说明理由，避免预测实际切片数量或猜测文档内容。"
    "返回完整的分块参数和简短中文理由。"
)


# 三项参数决定分块算法、子块长度和重叠。禁止额外注入索引或模型字段。
class ChunkingConfig(BaseModel):
    model_config = ConfigDict(extra="forbid")

    chunk_strategy: ChunkStrategy
    child_chunk_size: ChunkSize
    child_chunk_overlap: ChunkOverlap

    # 重叠必须小于窗口长度，切块递归才能持续推进。
    @model_validator(mode="after")
    def _validate_overlap(self) -> Self:
        if self.child_chunk_overlap >= self.child_chunk_size:
            raise ValueError("child_chunk_overlap 必须小于 child_chunk_size")
        return self


# 模型返回可验证的参数与简短理由，用户采纳时由入库接口再次校验。
class ChunkingRecommendation(BaseModel):
    chunking: ChunkingConfig
    reason: Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=280)]


# PDF 只尝试页数与书签信息。文本只读有限前缀并归纳统计，文件名和原文留在本地。
def _profile_structure(source: Path, file_type: str) -> dict[str, int | bool]:
    try:
        with source.open("rb") as stream:
            if file_type == "PDF":
                reader = PdfReader(stream)
                if not reader.is_encrypted:
                    root = reader.trailer["/Root"]
                    page_count = root["/Pages"]["/Count"]
                    if isinstance(page_count, int) and page_count > 0:
                        return {"page_count": page_count, "has_pdf_outline": "/Outlines" in root}
            elif file_type in {"MD", "TXT", "MARKDOWN"}:
                sample = stream.read(_TEXT_SAMPLE_BYTES).decode("utf-8", errors="replace")
                return {
                    "sample_chars": len(sample),
                    "sample_markdown_headings": len(_HEADING.findall(sample)),
                    "sample_nonempty_lines": sum(bool(line.strip()) for line in sample.splitlines()),
                }
    except Exception:
        # 格式元数据可能不完整，仍可用已知的格式与文件大小给出建议。
        logger.debug("无法读取可选文档结构信息", file_type=file_type, exc_info=True)
    return {}


# 限定取样和模型调用的总等待时间。失败返回独立业务错误，用户仍能按默认值提交。
async def recommend_chunking(
    source: Path, *, file_type: str, size_bytes: int, defaults: ChunkingConfig,
) -> ChunkingRecommendation:
    try:
        async with asyncio.timeout(_RECOMMENDATION_TIMEOUT_SECONDS):
            profile = await asyncio.to_thread(_profile_structure, source, file_type)
            model = get_role_model("chunking_advisor", with_fallback=False).with_structured_output(
                ChunkingRecommendation,
                method="function_calling",
            )
            return ChunkingRecommendation.model_validate(await model.ainvoke([
                SystemMessage(content=_PROMPT),
                HumanMessage(content=json.dumps({
                    "file_type": file_type,
                    "size_bytes": size_bytes,
                    "structure": profile,
                    "defaults": defaults.model_dump(),
                }, ensure_ascii=False)),
            ]))
    except Exception:
        logger.warning("获取分块策略建议失败", file_type=file_type, exc_info=True)
        raise ApplicationError(
            "暂时无法生成分块建议，可以使用知识库默认配置入库。",
            code="CHUNKING_RECOMMENDATION_UNAVAILABLE",
            status_code=503,
        ) from None
