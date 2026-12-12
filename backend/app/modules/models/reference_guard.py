# 跨领域模型引用守卫与重建索引插件注册表：彻底解耦 models 模块与 knowledge 等下游业务域。

from __future__ import annotations

from collections.abc import Awaitable, Callable, Collection
from typing import TYPE_CHECKING, Any, Protocol
from uuid import UUID

from sqlalchemy.ext.asyncio import AsyncSession

if TYPE_CHECKING:
    from .repository import ModelCatalogRepository


class ModelReferenceGuard(Protocol):
    """跨领域模型引用守卫协议（Plugin Seam）：隔离目录服务与角色、知识库、语音等下游依赖。"""

    @property
    def name(self) -> str: ...

    async def find_references(self, user_id: int, model_ids: Collection[str]) -> list[Any]: ...

    async def clear_references(self, user_id: int, model_ids: Collection[str]) -> None: ...


ModelReferenceGuardFactory = Callable[[AsyncSession], ModelReferenceGuard]
ModelReindexHook = Callable[[AsyncSession, str, UUID, int | None], Awaitable[int]]

_guard_factories: dict[str, ModelReferenceGuardFactory] = {}
_reindex_hooks: dict[str, ModelReindexHook] = {}


def register_model_reference_guard(name: str, factory: ModelReferenceGuardFactory) -> None:
    """注册外部领域的模型引用守卫工厂（幂等覆盖同名插件）。"""
    _guard_factories[name] = factory


def unregister_model_reference_guard(name: str) -> None:
    """移除已注册的外部模型引用守卫工厂（主要用于单元测试隔离）。"""
    _guard_factories.pop(name, None)


def list_registered_reference_guards() -> tuple[str, ...]:
    """返回已注册外部引用守卫插件名称列表。"""
    return tuple(_guard_factories.keys())


def build_registered_reference_guards(session: AsyncSession) -> list[ModelReferenceGuard]:
    """按注册顺序为当前数据库会话实例化所有外部模型引用守卫。"""
    return [factory(session) for factory in _guard_factories.values()]


def register_model_reindex_hook(name: str, hook: ModelReindexHook) -> None:
    """注册向量模型代际切换时的下游重建索引钩子（幂等覆盖同名插件）。"""
    _reindex_hooks[name] = hook


def unregister_model_reindex_hook(name: str) -> None:
    """移除已注册的模型重建索引钩子（主要用于单元测试隔离）。"""
    _reindex_hooks.pop(name, None)


async def run_model_reindex_hooks(
    session: AsyncSession,
    model_id: str,
    catalog_id: UUID,
    *,
    user_id: int | None = None,
) -> int:
    """在当前目录写事务内依次触发所有下游重建索引钩子并累加受影响条目数。"""
    total = 0
    for hook in _reindex_hooks.values():
        total += await hook(session, model_id, catalog_id, user_id)
    return total


class RoleBindingReferenceGuard:
    """角色绑定引用守卫：检查并清理默认职责绑定。"""

    def __init__(self, repo: ModelCatalogRepository) -> None:
        self._repo = repo

    @property
    def name(self) -> str:
        return "roles"

    async def find_references(self, user_id: int, model_ids: Collection[str]) -> list[str]:
        return await self._repo.referenced_roles(model_ids, user_id)

    async def clear_references(self, user_id: int, model_ids: Collection[str]) -> None:
        await self._repo.clear_model_references(model_ids, user_id)


__all__ = [
    "ModelReferenceGuard",
    "ModelReferenceGuardFactory",
    "ModelReindexHook",
    "RoleBindingReferenceGuard",
    "build_registered_reference_guards",
    "list_registered_reference_guards",
    "register_model_reference_guard",
    "register_model_reindex_hook",
    "run_model_reindex_hooks",
    "unregister_model_reference_guard",
    "unregister_model_reindex_hook",
]
