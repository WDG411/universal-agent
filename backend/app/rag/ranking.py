from dataclasses import dataclass
from math import isfinite
from uuid import UUID

from langchain_core.documents import Document

_RRF_CONSTANT = 60


@dataclass(frozen=True, slots=True)
class Candidate:
    parent_id: UUID
    excerpt: str
    score: float


def rank_unique_parents(hits: list[tuple[Document, float]]) -> list[Candidate]:
    """每条查询中，每个父块最多占一个名次，保留排名最高的子块供精排。"""
    parents: dict[UUID, Candidate] = {}
    for doc, raw_score in hits:
        try:
            parent_id = UUID(str(doc.metadata.get("parent_id", "")))
            score = float(raw_score)
        except (ValueError, TypeError):
            continue
        if isfinite(score):
            parents.setdefault(parent_id, Candidate(parent_id, doc.page_content, score))
    return list(parents.values())


def fuse_parent_rankings(rankings: list[list[Candidate]]) -> list[Candidate]:
    """跨查询按排名融合，避免直接混合量纲不同的召回分数。"""
    rankings = [ranking for ranking in rankings if ranking]
    if len(rankings) < 2:
        return rankings[0] if rankings else []

    scores: dict[UUID, float] = {}
    best_excerpt: dict[UUID, tuple[int, str]] = {}
    for ranking in rankings:
        for rank, candidate in enumerate(ranking, 1):
            parent_id = candidate.parent_id
            scores[parent_id] = scores.get(parent_id, 0.0) + 1 / (_RRF_CONSTANT + rank)
            if parent_id not in best_excerpt or rank < best_excerpt[parent_id][0]:
                best_excerpt[parent_id] = rank, candidate.excerpt

    # 并列时优先保留原查询次序，因为字典按首次出现顺序迭代。
    return [
        Candidate(parent_id, best_excerpt[parent_id][1], scores[parent_id])
        for parent_id in sorted(scores, key=scores.__getitem__, reverse=True)
    ]
