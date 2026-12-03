# 验证模型控制台权限、独立连接、密钥保护、可编辑字段以及向量索引重建。

import asyncio  # 使用 Python 异步任务与事件循环。
import json  # 编解码 JSON 协议与持久化数据。
import sys  # 读取操作系统标识及模块运行环境。
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer  # 引入供本文件共用的 BaseHTTPRequestHandler、ThreadingHTTPServer。
from threading import Event, Thread  # 引入供本文件共用的 Event、Thread。
from uuid import UUID, uuid4  # 生成独立的随机标识。
from unittest.mock import AsyncMock, patch  # 模拟协程并记录等待参数，并在测试范围内替换外部依赖。

from fastapi.testclient import TestClient  # 引入 TestClient，供下文使用。
from psycopg import connect  # 引入 connect，供下文使用。
from psycopg.types.json import Jsonb  # 引入 Jsonb，供下文使用。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.infra.llm import get_chat_model, model_registry
from app.bootstrap import _resolve_agent_model
from app.modules.runs.engine.state import ModelSelection  # 按内部名称解析显式指定的模型。
from app.main import app  # 引入 app，供下文使用。
from app.modules.knowledge.ingestion.splitter import ParentChildSplitter
from app.modules.knowledge.ingestion.strategies import IngestionStrategies
from app.modules.knowledge.ingestion.titles import normalize_document_headings
from app.modules.knowledge.ingestion.worker import _process_next  # 引入 _process_next，供下文使用。
from app.modules.models.service import refresh_model_catalog  # 按数据库版本刷新进程内模型目录。

if sys.platform == "win32":  # 仅当条件成立时执行：sys的 platform等于「win32」。
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())  # 调用 set_event_loop_policy 处理当前值。


def _login(client: TestClient, username: str) -> dict[str, str]:  # 声明 _login 入口，具体输入和返回值由签名约束。
    payload = {"username": username, "password": "test-password-123"}  # 设置结构化载荷。
    client.post("/api/auth/register", json=payload).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
    response = client.post("/api/auth/login", json=payload)  # post 的结果，结果存入HTTP 响应。
    response.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
    return {"Authorization": f"Bearer {response.json()['access_token']}"}  # 返回键值映射。


def _admin(client: TestClient) -> dict[str, str]:  # 声明 _admin 入口，具体输入和返回值由签名约束。
    name = f"model_admin_{uuid4().hex[:10]}"  # 设置name。
    headers = _login(client, name)  # _login 的结果，结果存入headers。
    with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
        connection.execute("UPDATE identity.users SET is_admin = true WHERE username = %s", (name,))  # 调用 execute 处理当前值。
    return headers  # 返回headers。


def _entry(client: TestClient, headers: dict, name: str) -> dict:  # 声明 _entry 入口，具体输入和返回值由签名约束。
    response = client.get("/api/models/list", headers=headers)  # 查找指定键并允许按默认值处理缺失，结果存入HTTP 响应。
    response.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
    return next(row for row in response.json()["models"] if row["upstream_name"] == name)  # 返回读取迭代器中的首个匹配值。


def _platform(client: TestClient, headers: dict, name: str) -> dict:  # 声明 _platform 入口，具体输入和返回值由签名约束。
    response = client.get("/api/models/list", headers=headers)  # 查找指定键并允许按默认值处理缺失，结果存入HTTP 响应。
    response.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
    return next(row for row in response.json()["platforms"] if row["name"] == name)  # 返回读取迭代器中的首个匹配值。


# 验证 model console shares platform connection and preserves generated id 场景。
def test_model_console_shares_platform_connection_and_preserves_generated_id(configure_ollama_catalog):
    # 使用测试 HTTP 服务校验 SDK 实际发出的路径、Authorization 和上游模型名。
    received = []  # 设置received。

    class Upstream(BaseHTTPRequestHandler):  # 定义 Upstream 的数据结构与行为。
        def do_POST(self):  # 声明 do_POST 入口，具体输入和返回值由签名约束。
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))  # loads 的结果，结果存入当前请求。
            received.append((self.path, self.headers.get("Authorization"), request["model"]))  # 把当前项追加到末尾。
            payload = json.dumps({  # encode 的结果，结果存入结构化载荷。
                "id": "chatcmpl-test", "object": "chat.completion", "created": 1, "model": request["model"],  # 将id加入当前映射。
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ready"}, "finish_reason": "stop"}],  # 将choices加入当前映射。
            }).encode()  # 补充当前集合的这一项。
            self.send_response(200)  # 调用 send_response 处理当前值。
            self.send_header("Content-Type", "application/json")  # 调用 send_header 处理当前值。
            self.send_header("Content-Length", str(len(payload)))  # 调用 send_header 处理当前值。
            self.end_headers()  # 执行 end_headers 步骤。
            self.wfile.write(payload)  # 调用 write 处理当前值。

    first_name = f"custom-{uuid4().hex[:10]}"  # 设置first_name。
    revised_name = f"{first_name}-rev"  # 设置revised_name。
    secret = "fixture-api-key-" + uuid4().hex  # 设置secret。
    with ThreadingHTTPServer(("127.0.0.1", 0), Upstream) as upstream, TestClient(app) as client:  # 在受控上下文中创建 ThreadingHTTPServer 实例，退出时自动清理。
        runner = Thread(target=upstream.serve_forever, daemon=True)  # 创建 Thread 实例，结果存入runner。
        runner.start()  # 执行 start 步骤。
        admin = _admin(client)  # _admin 的结果，结果存入admin。
        member = _login(client, f"model_member_{uuid4().hex[:10]}")  # _login 的结果，结果存入member。
        owner = client.get("/api/auth/me", headers=admin).json()["id"]
        member_before = client.get("/api/meta/models", headers=member).json()["roles"]
        assert member_before == {}
        configure_ollama_catalog(client, admin, embedding=False)
        original_role = client.get("/api/meta/models", headers=admin).json()["roles"]["router"]  # 设置original_role。
        platform_body = {  # 设置platform_body。
            "name": first_name, "provider": "openai",  # 将name加入当前映射。
            "base_url": f"http://127.0.0.1:{upstream.server_port}/v1", "api_key": secret,  # 将上游请求地址加入当前映射。
        }  # 结束当前键值映射。
        model_ids = []  # 设置model_ids。
        platform_id = None  # 设置platform_id。
        changed_role = False  # 设置changed_role。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            assert client.get("/api/models/list", headers=member).json()["can_manage"]  # 验证反向条件，防止不应发生的行为。
            assert client.post("/api/models/platforms/create", json=platform_body, headers=member).status_code == 403  # 验证HTTP 状态码等于403。
            # post 的结果，结果存入invalid。
            invalid = client.post("/api/models/platforms/create", json={**platform_body, "base_url": "invalid"}, headers=admin)
            assert invalid.status_code == 422 and secret not in invalid.text  # 验证HTTP 状态码等于422且secret不在invalid的 text满足本用例的预期。
            client.post("/api/models/platforms/create", json=platform_body, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
            platform = _platform(client, admin, first_name)  # _platform 的结果，结果存入platform。
            platform_id = platform["id"]  # 设置platform_id。
            # 验证platform中指定的项且platform中指定的项等于platform_body中指定的项满足本用例的预期。
            assert platform["has_api_key"] and platform["base_url"] == platform_body["base_url"]
            # 验证「api_key」不在platform且「api_key_ciphertext」不在platform满足本用例的预期。
            assert "api_key" not in platform and "api_key_ciphertext" not in platform
            assert first_name not in {item["name"] for item in client.get("/api/models/list", headers=member).json()["platforms"]}  # 验证_platform 的结果中指定的项指向空值。

            second_name = first_name + "-second"  # 设置second_name。
            body = {"display_name": "测试模型", "platform_id": platform_id, "kind": "chat"}  # 设置body。
            for name in (first_name, second_name):  # 逐项处理有序元组中的 name。
                # 让 HTTP 非成功响应立即导致测试失败。
                client.post("/api/models/create", json={**body, "upstream_name": name}, headers=admin).raise_for_status()
                entry = _entry(client, admin, name)  # _entry 的结果，结果存入entry。
                model_ids.append(entry["id"])  # 把当前项追加到末尾。
                assert entry["platform_id"] == platform_id and "base_url" not in entry  # 验证entry中指定的项等于platform_id且「base_url」不在entry满足本用例的预期。
                reply = _resolve_agent_model("normal", ModelSelection(entry["id"], user_id=owner))
                assert reply.invoke("test").content == "ready"  # 验证正文内容等于「ready」。
                assert received[-1] == ("/v1/chat/completions", f"Bearer {secret}", name)  # 验证received中指定的项等于有序元组。
            model_id = model_ids[0]  # 设置内部模型 ID。
            assert UUID(model_id).version == 4
            duplicate = client.post("/api/models/create", json={**body, "upstream_name": first_name}, headers=admin)
            assert (duplicate.status_code, duplicate.json()["code"]) == (409, "MODEL_ALREADY_EXISTS")
            assert client.post("/api/models/create", json={**body, "upstream_name": first_name}, headers=member).status_code == 404
            assert client.post("/api/models/set-role", json={"role": "router", "model_id": model_id}, headers=member).status_code == 404
            member_thread = client.post("/api/chat-thread/create", headers=member, json={}).json()["thread_id"]
            foreign_run = client.post("/api/chat/stream", headers=member, json={
                "thread_id": member_thread, "message": "test", "models": {"normal": model_id},
            })
            assert (foreign_run.status_code, foreign_run.json()["code"]) == (422, "INVALID_ROLE_MODEL")  # 验证startswith 的结果满足本用例的预期。

            update = {**body, "id": model_id, "upstream_name": revised_name, "temperature": 0.4}  # 设置update。
            client.post("/api/models/update", json=update, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
            assert _entry(client, admin, revised_name)["id"] == model_id  # 验证_entry 的结果中指定的项等于内部模型 ID。
            with connect(settings.db.checkpoint_url) as db:  # 在受控上下文中connect 的结果，退出时自动清理。
                (ciphertext,) = db.execute(  # fetchone 的结果，结果存入(ciphertext,)。
                    "SELECT api_key_ciphertext FROM model_catalog.platforms WHERE id = %s", (platform_id,),  # 使用platform_id作为当前表达式的输入。
                ).fetchone()  # 补全当前多行表达式的组成项。
                assert secret.encode() not in ciphertext  # 验证encode 的结果不在ciphertext。

            # 同一平台轮换 Key 后，两个模型都向各自的上游型号发送新认证。
            platform_edit = {key: value for key, value in platform_body.items() if key != "api_key"} | {"id": platform_id}  # 设置platform_edit。
            # post 的结果，结果存入unsafe。
            unsafe = client.post("/api/models/platforms/update", json={**platform_edit, "base_url": "https://invalid.example/v1"}, headers=admin)
            assert unsafe.status_code == 422  # 验证HTTP 状态码等于422。
            rotated = "rotated-" + uuid4().hex  # 设置rotated。
            # 让 HTTP 非成功响应立即导致测试失败。
            client.post("/api/models/platforms/update", json={**platform_edit, "api_key": rotated}, headers=admin).raise_for_status()
            for ident, name in zip(model_ids, (revised_name, second_name), strict=True):  # 逐项处理zip 的结果中的 有序元组。
                assert get_chat_model(ident, user_id=owner).invoke("test").content == "ready"  # 验证正文内容等于「ready」。
                assert received[-1][1:] == (f"Bearer {rotated}", name)  # 验证received中指定的项中指定的项等于有序元组。

            delete_platform = "/api/models/platforms/delete"
            confirmation = {"id": platform_id, "model_ids": model_ids}
            for ids in ([], model_ids[:1], [*model_ids, "model-from-another-platform"]):
                stale = client.post(delete_platform, json={**confirmation, "model_ids": ids}, headers=admin)
                assert (stale.status_code, stale.json()["code"]) == (409, "MODEL_PLATFORM_MODELS_CHANGED")
            assert client.post(delete_platform, json=confirmation, headers=member).status_code == 404
            # 验证HTTP 状态码等于422。
            assert client.post("/api/models/set-role", json={"role": "embedding", "model_id": model_id}, headers=admin).status_code == 422
            # 让 HTTP 非成功响应立即导致测试失败。
            client.post("/api/models/set-role", json={"role": "router", "model_id": model_id}, headers=admin).raise_for_status()
            assert client.get("/api/meta/models", headers=member).json()["roles"] == member_before
            changed_role = True  # 设置changed_role。
            assert client.get("/api/meta/models", headers=admin).json()["model_labels"][model_id] == "测试模型"  # 验证json 的结果中指定的项中指定的项等于「测试模型」。
            assert client.post("/api/models/delete", json={"id": model_id}, headers=admin).status_code == 409  # 验证HTTP 状态码等于409。
            blocked = client.post(delete_platform, json=confirmation, headers=admin)
            assert (blocked.status_code, blocked.json()["code"]) == (409, "MODEL_IN_USE")
            assert blocked.json()["detail"]["roles"]
            assert _entry(client, admin, second_name)["id"] == model_ids[1]
            assert _platform(client, admin, first_name)["id"] == platform_id

            client.post("/api/models/set-role", json={"role": "router", "model_id": original_role}, headers=admin).raise_for_status()
            changed_role = False
            client.post(delete_platform, json=confirmation, headers=admin).raise_for_status()
            catalog = client.get("/api/models/list", headers=admin).json()
            assert all(entry["id"] != platform_id for entry in catalog["platforms"])
            assert not set(model_ids).intersection(entry["id"] for entry in catalog["models"])
            assert not set(model_ids).intersection(model_registry.for_user(owner).list_models())
            model_ids.clear()
            platform_id = None
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            if changed_role:  # 仅当条件成立时执行：changed_role。
                client.post("/api/models/set-role", json={"role": "router", "model_id": original_role}, headers=admin)  # 调用 post 处理当前值。
            for model in model_ids:  # 逐项处理model_ids中的 模型客户端。
                client.post("/api/models/delete", json={"id": model}, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
            if platform_id:  # 仅当条件成立时执行：platform_id。
                client.post("/api/models/platforms/delete", json={"id": platform_id}, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
            upstream.shutdown()  # 执行 shutdown 步骤。
            runner.join(timeout=2)  # 用指定分隔符拼接内容。


def test_platform_address_change_enqueues_previously_indexed_document():  # 验证 platform address change enqueues previously indexed document 场景。
    suffix = uuid4().hex[:10]  # 设置suffix。
    name = f"embedding-{suffix}"  # 设置name。
    kb_id, doc_id, parent_id = uuid4(), uuid4(), uuid4()  # 设置(kb_id, doc_id, parent_id)。
    with TestClient(app) as client:  # 在受控上下文中patch 的结果，退出时自动清理。
        admin = _admin(client)  # _admin 的结果，结果存入admin。
        owner = client.get("/api/auth/me", headers=admin).json()["id"]  # 设置owner。
        platform_body = {"name": name, "provider": "ollama", "base_url": "http://127.0.0.1:11434"}  # 设置platform_body。
        client.post('/api/models/platforms/create', json=platform_body, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        platform_id = _platform(client, admin, name)['id']  # 设置platform_id。
        body = {"upstream_name": name, "display_name": name, "platform_id": platform_id, "kind": "embedding", "dimensions": 768}  # 设置body。
        client.post("/api/models/create", json=body, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        ident = _entry(client, admin, name)["id"]  # 设置ident。
        old_index = model_registry.for_user(owner).embedding_index_key(ident)  # embedding_index_key 的结果，结果存入old_index。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            # 创建 Jsonb 实例，结果存入strategy。
            strategy = Jsonb({"chunk_strategy": "recursive_character", "child_chunk_size": 256, "child_chunk_overlap": 32})
            with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
                connection.execute(  # 调用 execute 处理当前值。
                    # 提供当前调用所需的文本或标识。
                    "INSERT INTO knowledge.bases (id, user_id, name, embedding_model, config) VALUES (%s, %s, 'test', %s, '{}')",
                    (kb_id, owner, ident),  # 使用知识库 ID作为当前表达式的输入。
                )  # 上下文全部进入后执行下面的步骤。
                # 调用 execute 处理当前值。
                connection.execute(
                    "\n"  # 保留 SQL 文本边界。
                    "                    INSERT INTO knowledge.documents\n"  # 写入稳定的测试用文档。
                    "                    (id, kb_id, user_id, file_name, file_type, size_bytes, storage_path, status, parent_chunks, child_chunks)\n"  # 声明文档归属、存储和现有切片计数。
                    "                    VALUES (%s, %s, %s, 'test.txt', 'TXT', 1, %s, 'ready', 1, 1)\n"  # 模拟有一父块和一子块的就绪文件。
                    "                ", (doc_id, kb_id, owner, f"fake-{suffix}"))  # 使用知识库 ID作为当前表达式的输入。
                connection.execute(  # 调用 execute 处理当前值。
                    "INSERT INTO knowledge.parent_chunks (id, doc_id, content) VALUES (%s, %s, 'saved source')",  # 提供当前调用所需的文本或标识。
                    (parent_id, doc_id),  # 使用文档 ID作为当前表达式的输入。
                )  # 上下文全部进入后执行下面的步骤。
                # 调用 execute 处理当前值。
                connection.execute(
                    "\n"  # 保留 SQL 文本边界。
                    "                    INSERT INTO knowledge.ingestion_jobs\n"  # 构造一条已有的成功入库任务。
                    "                    (doc_id, user_id, status, chunking, embedding_model, started_at, finished_at)\n"  # 为原始成功记录保存分块配置和执行时间。
                    "                    VALUES (%s, %s, 'succeeded', %s, %s, now(), now())\n"  # 写入固定成功状态与用例配置，供后续重建复用。
                    "                ", (doc_id, owner, strategy, ident))  # 使用ident作为当前表达式的输入。
            blocked = client.post("/api/models/platforms/delete", json={"id": platform_id, "model_ids": [ident]}, headers=admin)
            assert (blocked.status_code, blocked.json()["code"]) == (409, "MODEL_IN_USE")
            detail = blocked.json()["detail"]
            assert detail["knowledge_bases"] == ["test"]
            assert detail["ingestion_jobs"] == [{"file_name": "test.txt", "knowledge_base": "test", "status": "succeeded"}]
            assert _entry(client, admin, name)["id"] == ident
            own = client.post("/api/models/delete", json={"id": ident}, headers=admin)
            assert own.status_code == 409 and own.json()["detail"] == detail

            other_admin = _admin(client)
            other_id = client.get("/api/auth/me", headers=other_admin).json()["id"]
            try:
                blocked = client.post("/api/models/delete", json={"id": ident}, headers=other_admin)
                assert blocked.status_code == 404
            finally:
                with connect(settings.db.checkpoint_url) as connection:
                    connection.execute("DELETE FROM identity.users WHERE id = %s", (other_id,))

            response = client.post('/api/models/platforms/update', json={  # post 的结果，结果存入HTTP 响应。
                **platform_body, 'id': platform_id, 'base_url': 'http://127.0.0.1:11435',  # 将附加键值展开到调用或映射中。
            }, headers=admin)  # 为调用传入 headers。
            response.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
            assert response.json()["reindex_documents"] == 1  # 验证json 的结果中指定的项等于1。
            assert model_registry.for_user(owner).embedding_index_key(ident) != old_index  # 验证embedding_index_key 的结果不同于old_index。
            with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
                # 验证fetchone 的结果等于有序元组。
                assert connection.execute("SELECT status FROM knowledge.documents WHERE id = %s", (doc_id,)).fetchone() == ("processing",)
                assert connection.execute(  # 验证fetchall 的结果等于有序列表。
                    # 使用文档 ID作为当前表达式的输入。
                    "SELECT status, reuse_parent_chunks FROM knowledge.ingestion_jobs WHERE doc_id = %s ORDER BY id", (doc_id,),
                ).fetchall() == [("succeeded", False), ("queued", True)]  # 使用固定值明确本项参数。

            # 文件路径故意不存在。重建应走父块切分并保持引用 ID，而不是调用解析器。
            store = AsyncMock()
            parse_document = AsyncMock()
            strategies = IngestionStrategies(
                parse=parse_document,
                normalize_titles=normalize_document_headings,
                chunker=ParentChildSplitter(),
                open_index=AsyncMock(return_value=store),
            )
            assert client.portal is not None
            assert client.portal.call(_process_next, Event(), refresh_model_catalog, strategies)
            parse_document.assert_not_called()
            indexed = store.write.await_args.args[0]
            assert indexed[0].parent_id == parent_id
            with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
                # 验证fetchone 的结果等于有序元组。
                assert connection.execute("SELECT status FROM knowledge.documents WHERE id = %s", (doc_id,)).fetchone() == ("ready",)
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
                connection.execute("DELETE FROM knowledge.bases WHERE id = %s", (kb_id,))  # 调用 execute 处理当前值。
            client.post("/api/models/delete", json={"id": ident}, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
            client.post('/api/models/platforms/delete', json={'id': platform_id}, headers=admin).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。

# 模型更新允许旧索引写入中的任务保留解析结果，只有新代际最终可见。
def test_model_change_during_vector_write_requeues_cached_document(configure_ollama_catalog):  # 验证管理员与在途入库的乐观代际交叉。
    name = f"generation-{uuid4().hex[:8]}"  # 构造独立的向量平台。
    entered, release = Event(), Event()  # 让旧集合的写入停在可控位置。
    old_store, new_store = AsyncMock(), AsyncMock()  # 模拟物理集合和上游向量调用。
    generations = []  # 保存实际打开的代际顺序。

    async def write_old(_documents):  # 记录旧代际已开始写入，再等待管理员提交。
        entered.set()  # 允许测试线程更新模型。
        assert await asyncio.to_thread(release.wait, 5)  # 模拟外部 I/O 有界等待。

    async def store_for_generation(model_name, catalog_id, user_id):
        assert str(catalog_id) == model_registry.for_user(user_id).embedding_index_key(model_name)
        generations.append(catalog_id)
        return old_store if len(generations) == 1 else new_store  # 切换后必须打开新目标。

    old_store.write.side_effect = write_old
    parsed = AsyncMock(return_value="# 测试文档\n这是会被索引的正文。")  # 通过检查点验证只解析一次。
    strategies = IngestionStrategies(
        parse=parsed,
        normalize_titles=normalize_document_headings,
        chunker=ParentChildSplitter(),
        open_index=store_for_generation,
    )
    with TestClient(app) as client:  # API 与测试线程中的独立 Worker 共用真实 PostgreSQL。
        admin = _admin(client)  # 管理员可更新模型平台。
        configure_ollama_catalog(client, admin, chat=False)
        platform_body = {"name": name, "provider": "ollama", "base_url": "http://127.0.0.1:11434"}  # 建立独立平台。
        client.post("/api/models/platforms/create", headers=admin, json=platform_body).raise_for_status()  # 保存平台。
        platform_id = _platform(client, admin, name)["id"]  # 取得引用标识。
        model_body = {"platform_id": platform_id, "upstream_name": name, "display_name": name, "kind": "embedding", "dimensions": 768}  # 测试向量模型。
        client.post("/api/models/create", headers=admin, json=model_body).raise_for_status()  # 保存模型目录。
        model_id = _entry(client, admin, name)["id"]  # 知识库使用该模型。
        kb = client.post("/api/knowledge/create", headers=admin, json={"name": name}).json()  # 创建测试知识库。
        kb_id = kb["kb_id"]  # 保存测试清理目标。
        config = {**kb["config"], "embedding_model": model_id}  # 文档上传前选择测试嵌入模型。
        client.post("/api/knowledge/update-config", headers=admin, json={"kb_id": kb_id, "config": config}).raise_for_status()  # 更新向量索引配置。
        sent = client.post(  # 文件通过真实 API 写入共享存储。
            "/api/knowledge/document-upload", headers=admin, data={"kb_id": kb_id},  # 选择目标知识库。
            files={"file": ("source.txt", b"test before indexing", "text/plain")},  # 本地文本输入。
        )  # 取得文档身份。
        sent.raise_for_status()  # 校验上传完成。
        doc_id = sent.json()["doc_id"]  # 使用上传接口返回的文档 ID。
        client.post("/api/knowledge/document-ingest", headers=admin, json={"doc_id": doc_id}).raise_for_status()  # 进入持久队列。
        first = client.portal.start_task_soon(_process_next, Event(), refresh_model_catalog, strategies)
        try:
            assert entered.wait(5)
            changed = client.post(
                "/api/models/platforms/update", headers=admin,
                json={**platform_body, "id": platform_id, "base_url": "http://127.0.0.1:11435"},
            )
            assert changed.status_code == 200 and changed.json()["reindex_documents"] == 0
        finally:
            release.set()
        assert first.result(5)
        assert old_store.clear_document.await_count == 2
        before = client.get("/api/knowledge/list", headers=admin).json()
        doc = next(item["documents"][0] for item in before if item["kb_id"] == kb_id)
        assert doc["status"] == "processing" and doc["ingest_stage"] == "queued"
        assert client.portal.call(_process_next, Event(), refresh_model_catalog, strategies)
        parsed.assert_awaited_once()
        assert len(set(generations)) == 2
        after = client.get("/api/knowledge/list", headers=admin).json()
        doc = next(item["documents"][0] for item in after if item["kb_id"] == kb_id)
        assert doc["status"] == "ready"
        with patch("app.modules.knowledge.service.get_embedding_store", return_value=new_store):  # 清理时也隔离真实向量服务。
            client.post("/api/knowledge/delete", headers=admin, json={"kb_id": kb_id}).raise_for_status()  # 删除文档与任务历史。
        client.post("/api/models/delete", headers=admin, json={"id": model_id}).raise_for_status()  # 删除独立模型。
        client.post("/api/models/platforms/delete", headers=admin, json={"id": platform_id}).raise_for_status()  # 删除测试平台。

def test_new_account_starts_with_an_empty_catalog():
    with TestClient(app) as client:
        headers = _login(client, f"empty_catalog_{uuid4().hex[:10]}")
        catalog = client.get("/api/models/list", headers=headers)
        catalog.raise_for_status()
        settings = catalog.json()
        assert settings["platforms"] == settings["models"] == []
        assert all(not role["model_id"] for role in settings["roles"])
        assert next(item for item in settings["providers"] if item["name"] == "dashscope")["requires_api_key"]

        meta = client.get("/api/meta/models", headers=headers).json()
        assert meta["loaded_models"] == [] and meta["roles"] == {}
        assert all(not option["models"] for option in meta["role_options"])

        platform = {"name": "My cloud", "provider": "dashscope"}
        rejected = client.post("/api/models/platforms/create", json=platform, headers=headers)
        assert (rejected.status_code, rejected.json()["code"]) == (422, "MODEL_API_KEY_REQUIRED")
        assert client.get("/api/models/list", headers=headers).json()["platforms"] == []

        client.post("/api/models/platforms/create", json={**platform, "api_key": "fixture-key"}, headers=headers).raise_for_status()
        saved = _platform(client, headers, "My cloud")
        clear = client.post("/api/models/platforms/update", headers=headers, json={
            **platform, "id": saved["id"], "api_key": None,
        })
        assert (clear.status_code, clear.json()["code"]) == (422, "MODEL_API_KEY_REQUIRED")
        assert _platform(client, headers, "My cloud")["has_api_key"]
        assert client.get("/api/models/list", headers=headers).json()["models"] == []


def test_import_bailian_models_uses_all_supported_kinds_and_keeps_existing_rows():
    with TestClient(app) as client:
        owner = _login(client, f"bailian_owner_{uuid4().hex[:10]}")
        other = _login(client, f"bailian_other_{uuid4().hex[:10]}")
        client.post("/api/models/platforms/create", headers=owner, json={
            "name": "Bailian", "provider": "dashscope", "api_key": "fixture-key",
        }).raise_for_status()
        platform_id = _platform(client, owner, "Bailian")["id"]
        client.post("/api/models/create", headers=owner, json={
            "platform_id": platform_id, "upstream_name": "qwen3.7-plus",
            "display_name": "My disabled model", "kind": "chat", "enabled": False,
        }).raise_for_status()
        before = _entry(client, owner, "qwen3.7-plus")
        endpoint = "/api/models/platforms/import-bailian"

        assert client.post(endpoint, headers=other, json={"id": platform_id}).status_code == 404
        imported = client.post(endpoint, headers=owner, json={"id": platform_id})
        imported.raise_for_status()
        assert imported.json()["added_models"] == 77

        snapshot = client.get("/api/models/list", headers=owner).json()
        models = {model["upstream_name"]: model for model in snapshot["models"]}
        assert len(models) == 78
        assert {model["kind"] for model in models.values()} == {"chat", "embedding", "rerank", "asr", "tts"}
        assert models["qwen3.7-text-embedding-flash"]["dimensions"] == 1024
        assert models["qwen3-rerank"]["kind"] == "rerank"
        assert models["qwen3.7-plus"] == before
        assert all(not role["model_id"] for role in snapshot["roles"])
        assert client.post(endpoint, headers=owner, json={"id": platform_id}).json()["added_models"] == 0


def test_chat_model_preferences_persist_per_account_and_clear_with_model(configure_ollama_catalog):
    with TestClient(app) as client:
        owner = _login(client, f"chat_prefs_owner_{uuid4().hex[:10]}")
        other = _login(client, f"chat_prefs_other_{uuid4().hex[:10]}")
        defaults = configure_ollama_catalog(client, owner)
        platform_id = _platform(client, owner, "Test Ollama")["id"]
        body = {"platform_id": platform_id, "upstream_name": "alternate-chat",
                "display_name": "Alternate chat", "kind": "chat"}
        client.post("/api/models/create", headers=owner, json=body).raise_for_status()
        model_id = _entry(client, owner, "alternate-chat")["id"]
        endpoint = "/api/models/set-chat-preference"
        meta = "/api/meta/models"
        preference = {"role": "normal", "model_id": model_id}
        assert client.post(endpoint, headers=other, json=preference).status_code == 404
        assert client.post(endpoint, headers=owner, json={**preference, "role": "embedding"}).status_code == 422

        client.post(endpoint, headers=owner, json=preference).raise_for_status()
        client.post(endpoint, headers=owner, json={"role": "reviewer", "model_id": defaults["chat"]}).raise_for_status()

        owner_meta = client.get(meta, headers=owner).json()
        assert owner_meta["chat_preferences"] == {"normal": model_id, "reviewer": defaults["chat"]}
        assert owner_meta["roles"]["normal"] == defaults["chat"]
        assert client.get(meta, headers=other).json()["chat_preferences"] == {}

        owner_id = client.get("/api/auth/me", headers=owner).json()["id"]
        with connect(settings.db.checkpoint_url) as db:
            assert db.execute(
                "SELECT model_id FROM model_catalog.chat_model_preferences WHERE user_id = %s AND role = 'normal'",
                (owner_id,),
            ).fetchone() == (model_id,)

        client.post(endpoint, headers=owner, json={**preference, "model_id": defaults["chat"]}).raise_for_status()
        assert client.get(meta, headers=owner).json()["chat_preferences"]["normal"] == defaults["chat"]
        client.post(endpoint, headers=owner, json={**preference, "model_id": None}).raise_for_status()
        assert client.get(meta, headers=owner).json()["chat_preferences"] == {"reviewer": defaults["chat"]}

        client.post(endpoint, headers=owner, json=preference).raise_for_status()
        client.post("/api/models/update", headers=owner, json={**body, "id": model_id, "enabled": False}).raise_for_status()
        assert client.get(meta, headers=owner).json()["chat_preferences"] == {"reviewer": defaults["chat"]}
        assert client.post(endpoint, headers=owner, json=preference).status_code == 422
        client.post("/api/models/delete", headers=owner, json={"id": model_id}).raise_for_status()
        with connect(settings.db.checkpoint_url) as db:
            assert db.execute(
                "SELECT 1 FROM model_catalog.chat_model_preferences WHERE user_id = %s AND role = 'normal'",
                (owner_id,),
            ).fetchone() is None
