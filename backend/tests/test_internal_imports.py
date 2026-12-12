"""Static AST gate for internal `app.*` imports, layer boundaries, and Deploy v1.1 runtime contract checks."""

from __future__ import annotations

import ast
from functools import lru_cache
from pathlib import Path

BACKEND_ROOT = Path(__file__).resolve().parents[1]
APP_ROOT = BACKEND_ROOT / "app"


def _module_file_for(module_name: str) -> tuple[Path | None, bool]:
    """Return (path, is_package) for an internal `app.*` module name."""
    parts = module_name.split(".")
    if not parts or parts[0] != "app":
        return None, False
    rel = Path(*parts[1:]) if len(parts) > 1 else Path()
    pkg_init = APP_ROOT / rel / "__init__.py"
    if pkg_init.is_file():
        return pkg_init, True
    py_file = (APP_ROOT / rel).with_suffix(".py") if len(parts) > 1 else None
    if py_file is not None and py_file.is_file():
        return py_file, False
    return None, False


def _submodule_exists(pkg_module: str, child: str) -> bool:
    path, _ = _module_file_for(f"{pkg_module}.{child}")
    return path is not None


@lru_cache(maxsize=512)
def _exported_names(file_path: Path) -> set[str]:
    """Collect top-level defined/imported names from a module AST (without executing it)."""
    tree = ast.parse(file_path.read_text(encoding="utf-8"), filename=str(file_path))
    names: set[str] = set()

    def _collect_target(node: ast.AST) -> None:
        if isinstance(node, ast.Name):
            names.add(node.id)
        elif isinstance(node, (ast.Tuple, ast.List)):
            for elt in node.elts:
                _collect_target(elt)

    def _collect_stmts(stmts: list[ast.stmt]) -> None:
        for stmt in stmts:
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                names.add(stmt.name)
            elif isinstance(stmt, ast.Assign):
                for target in stmt.targets:
                    _collect_target(target)
            elif isinstance(stmt, ast.AnnAssign):
                _collect_target(stmt.target)
            elif isinstance(stmt, ast.Import):
                for alias in stmt.names:
                    names.add((alias.asname or alias.name.split(".")[0]))
            elif isinstance(stmt, ast.ImportFrom):
                for alias in stmt.names:
                    if alias.name == "*":
                        names.add("*")
                    else:
                        names.add(alias.asname or alias.name)
            elif isinstance(stmt, (ast.If, ast.Try, ast.With, ast.AsyncWith)):
                _collect_stmts(stmt.body)
                if hasattr(stmt, "orelse"):
                    _collect_stmts(stmt.orelse)
                if isinstance(stmt, ast.Try):
                    for handler in stmt.handlers:
                        _collect_stmts(handler.body)
                    _collect_stmts(stmt.finalbody)

    _collect_stmts(tree.body)
    return names


def _resolve_relative_module(file_path: Path, level: int, module: str | None) -> str:
    rel = file_path.relative_to(BACKEND_ROOT).with_suffix("")
    parts = list(rel.parts)[:-1]
    up = level - 1
    base = parts[:-up] if up > 0 else parts
    if module:
        return ".".join([*base, *module.split(".")])
    return ".".join(base)


def _iter_imported_modules(py_file: Path) -> list[tuple[int, str]]:
    """Return `(lineno, imported_module_name)` for every import statement in `py_file`."""
    tree = ast.parse(py_file.read_text(encoding="utf-8"), filename=str(py_file))
    found: list[tuple[int, str]] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                found.append((node.lineno, alias.name))
        elif isinstance(node, ast.ImportFrom):
            if node.level > 0:
                found.append((node.lineno, _resolve_relative_module(py_file, node.level, node.module)))
            elif node.module:
                found.append((node.lineno, node.module))
    return found


def test_all_internal_app_imports_resolve() -> None:
    """Every `import app.*` and `from app.* / from .* import ...` must resolve to an existing module and symbol."""
    errors: list[str] = []

    for py_file in sorted(APP_ROOT.rglob("*.py")):
        rel_display = py_file.relative_to(BACKEND_ROOT)
        tree = ast.parse(py_file.read_text(encoding="utf-8"), filename=str(py_file))

        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    if alias.name == "app" or alias.name.startswith("app."):
                        target_path, _ = _module_file_for(alias.name)
                        if target_path is None:
                            errors.append(f"{rel_display}:{node.lineno}: 模块不存在 `import {alias.name}`")
            elif isinstance(node, ast.ImportFrom):
                if node.level > 0:
                    target_mod = _resolve_relative_module(py_file, node.level, node.module)
                elif node.module and (node.module == "app" or node.module.startswith("app.")):
                    target_mod = node.module
                else:
                    continue

                target_path, is_pkg = _module_file_for(target_mod)
                if target_path is None:
                    errors.append(f"{rel_display}:{node.lineno}: 模块不存在 `from {target_mod} import ...`")
                    continue

                exported = _exported_names(target_path)
                if "*" in exported:
                    continue
                for alias in node.names:
                    if alias.name == "*":
                        continue
                    if alias.name in exported:
                        continue
                    if is_pkg and _submodule_exists(target_mod, alias.name):
                        continue
                    errors.append(
                        f"{rel_display}:{node.lineno}: `{target_mod}` 中未找到导出符号 `{alias.name}`"
                    )

    assert not errors, "发现失效的内部模块导入:\n" + "\n".join(errors)


def test_layer_dependency_boundaries() -> None:
    """Enforce unidirectional architecture boundaries across core/common/infra/engine/auth/repositories."""
    violations: list[str] = []

    for py_file in sorted(APP_ROOT.rglob("*.py")):
        rel = py_file.relative_to(APP_ROOT)
        parts = rel.parts
        top = parts[0] if parts else ""
        stem = py_file.stem
        imports = _iter_imported_modules(py_file)

        for lineno, target in imports:
            if top in {"core", "common"}:
                if target.startswith(("app.modules", "app.infra")):
                    violations.append(f"app/{rel}:{lineno}: `{top}` 层禁止反向依赖 `{target}`")
            elif top == "infra":
                if target.startswith("app.modules"):
                    violations.append(f"app/{rel}:{lineno}: `infra` 层禁止反向依赖业务模块 `{target}`")
            elif parts[:2] == ("modules", "auth"):
                if target.startswith("app.modules.console"):
                    violations.append(f"app/{rel}:{lineno}: `auth` 模块禁止反向依赖 `console` (`{target}`)")
            elif parts[:2] == ("modules", "models"):
                if target.startswith("app.modules.knowledge"):
                    violations.append(f"app/{rel}:{lineno}: `models` 模块禁止反向依赖 `knowledge` (`{target}`)")
            elif parts[:3] == ("modules", "runs", "engine"):
                if target == "fastapi" or target.startswith("fastapi."):
                    violations.append(f"app/{rel}:{lineno}: `runs/engine` 禁止依赖 Web 框架 `{target}`")
                if target.startswith("app.modules.") and not target.startswith("app.modules.runs"):
                    violations.append(f"app/{rel}:{lineno}: `runs/engine` 禁止直接依赖其他业务模块 `{target}`")

            # 仓储层（repository*）严禁反向依赖 FastAPI，保持数据访问与 HTTP 层彻底解耦。
            if top == "modules" and "repository" in stem:
                if target == "fastapi" or target.startswith("fastapi."):
                    violations.append(f"app/{rel}:{lineno}: 仓储层禁止依赖 Web 框架 `{target}`")

    assert not violations, "发现违反单向分层架构边界的导入:\n" + "\n".join(violations)


def test_main_enforces_graceful_shutdown_and_health_version_fields() -> None:
    """Verify `backend/app/main.py` configures timeout_graceful_shutdown=5 and exposes git_sha/deployed_at."""
    source = (APP_ROOT / "main.py").read_text(encoding="utf-8")
    assert "timeout_graceful_shutdown=5" in source
    assert "APP_GIT_SHA" in source
    assert "APP_DEPLOYED_AT" in source
    assert '"git_sha"' in source
    assert '"deployed_at"' in source
