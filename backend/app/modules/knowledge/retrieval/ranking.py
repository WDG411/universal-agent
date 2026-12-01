# 按父块 ID 聚合子块命中。多次查询采用倒数排名融合（RRF），避免直接比较不同召回通道的分数。

from dataclasses import dataclass  # 引入 dataclass，供下文使用。
from math import isfinite  # 引入 isfinite，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from langchain_core.documents import Document  # 引入 Document，供下文使用。

_RRF_CONSTANT = 60  # 设置_RRF_CONSTANT。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class Candidate:  # 定义 Candidate 的数据结构与行为。
    parent_id: UUID  # 声明父块 ID的类型约束。
    excerpt: str  # 声明excerpt的类型约束。
    score: float  # 声明相关性分数的类型约束。


# 每条查询只给父块一个名次，跳过不合法的 ID 或分值。保留最高排名子块的摘录供精排。
def rank_unique_parents(hits: list[tuple[Document, float]]) -> list[Candidate]:  # 每条查询只给父块一个名次，跳过不合法的 ID 或分值。保留最高排名子块的摘录供精排。
    """每条查询中，每个父块最多占一个名次，保留排名最高的子块供精排。"""
    parents: dict[UUID, Candidate] = {}  # 设置parents并声明其类型。
    for doc, raw_score in hits:  # 逐项处理hits中的 有序元组。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            parent_id = UUID(str(doc.metadata.get("parent_id", "")))  # 解析标准 UUID，结果存入父块 ID。
            score = float(raw_score)  # float 的结果，结果存入相关性分数。
        except (ValueError, TypeError):  # 捕获有序元组并进入恢复或响应处理。
            continue  # 结束当前项的处理并检查下一项。
        if isfinite(score):  # 仅当条件成立时执行：isfinite 的结果。
            parents.setdefault(parent_id, Candidate(parent_id, doc.page_content, score))  # 用缺省值初始化映射键。
    return list(parents.values())  # 返回展开为列表。


# 合并多组命中的名次贡献。单组保留原排序与分值。
def fuse_parent_rankings(rankings: list[list[Candidate]]) -> list[Candidate]:  # 合并多组命中的名次贡献。单组保留原排序与分值。
    """跨查询按排名融合，避免直接混合量纲不同的召回分数。"""
    rankings = [ranking for ranking in rankings if ranking]  # 设置rankings。
    if len(rankings) < 2:  # 仅当条件成立时执行：统计元素数量小于2。
        return rankings[0] if rankings else []  # 返回按条件选取的结果。

    scores: dict[UUID, float] = {}  # 设置scores并声明其类型。
    best_excerpt: dict[UUID, tuple[int, str]] = {}  # 设置best_excerpt并声明其类型。
    for ranking in rankings:  # 逐项处理rankings中的 ranking。
        for rank, candidate in enumerate(ranking, 1):  # 逐项处理enumerate 的结果中的 有序元组。
            parent_id = candidate.parent_id  # 设置父块 ID。
            scores[parent_id] = scores.get(parent_id, 0.0) + 1 / (_RRF_CONSTANT + rank)  # 设置scores[parent_id]。
            # 仅当条件成立时执行：父块 ID不在best_excerpt或rank小于best_excerpt中指定的项中指定的项。
            if parent_id not in best_excerpt or rank < best_excerpt[parent_id][0]:
                best_excerpt[parent_id] = rank, candidate.excerpt  # 设置best_excerpt[parent_id]。

    # 并列时优先保留原查询次序，因为字典按首次出现顺序迭代。
    return [  # 返回逐项生成的列表。
        Candidate(parent_id, best_excerpt[parent_id][1], scores[parent_id])  # 使用固定值明确本项参数。
        for parent_id in sorted(scores, key=scores.__getitem__, reverse=True)  # 为调用传入 reverse。
    ]  # 结束参数声明，进入函数体。
