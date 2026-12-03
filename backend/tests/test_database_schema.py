# 用真实 PostgreSQL 验证 Docker 初始化结构和业务完整性，测试数据随外层事务回滚。

from datetime import datetime, timedelta, timezone  # 读取或表示带时间信息的业务值。
from uuid import uuid4  # 生成独立的随机标识。

import jwt  # 引入 jwt，供下文使用。
import pytest  # 声明测试用例、断言辅助和 fixtures。
from psycopg import connect  # 引入 connect，供下文使用。
from psycopg.errors import CheckViolation, ForeignKeyViolation, UniqueViolation

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.exceptions import UnauthorizedError  # 引入 UnauthorizedError，供下文使用。
from app.core.security import create_access_token, decode_access_token  # 引入供本文件共用的 create_access_token、decode_access_token。


def test_docker_schema_and_ingestion_constraints():  # 验证 docker schema and ingestion constraints 场景。
    with connect(settings.db.checkpoint_url) as db:  # 在受控上下文中connect 的结果，退出时自动清理。
        assert db.execute(  # 验证fetchone 的结果等于有序元组。
            "SELECT to_regclass('checkpoint.checkpoints') IS NOT NULL, "  # 提供当前调用所需的文本或标识。
            "to_regclass('checkpoint.checkpoint_migrations') IS NULL, "  # 提供当前调用所需的文本或标识。
            "to_regclass('model_catalog.platforms') IS NOT NULL"  # 提供当前调用所需的文本或标识。
        ).fetchone() == (True, True, True)  # 使用固定值明确本项参数。
        identifiers = [f"schema_{uuid4().hex}" for _ in range(2)]  # 设置identifiers。
        owner, another_user = [  # 设置(owner, another_user)。
            db.execute(  # 使用db作为当前表达式的输入。
                "INSERT INTO identity.users (username, password_hash) VALUES (%s, 'test') RETURNING id",  # 附加这行文字到当前模板或固定值。
                (name,),  # 使用name作为当前表达式的输入。
            ).fetchone()[0]  # 使用固定值明确本项参数。
            for name in identifiers  # 持续消费当前序列的元素。
        ]  # 上下文全部进入后执行下面的步骤。
        embedding = db.execute("SELECT model_id FROM model_catalog.role_bindings WHERE user_id = %s AND role = 'embedding'", (owner,)).fetchone()[0]
        db.execute("SET CONSTRAINTS ALL IMMEDIATE")
        kb_id, doc_id = uuid4(), uuid4()  # 设置(kb_id, doc_id)。
        db.execute(  # 调用 execute 处理当前值。
            "INSERT INTO knowledge.bases (id, user_id, name, embedding_model, config) "  # 提供当前调用所需的文本或标识。
            "VALUES (%s, %s, 'test', %s, '{}')",  # 提供当前调用所需的文本或标识。
            (kb_id, owner, embedding),  # 使用知识库 ID作为当前表达式的输入。
        )  # 上下文全部进入后执行下面的步骤。

        insert_doc = (  # 保存 insert_doc 使用的原始文本模板。
            "INSERT INTO knowledge.documents (id, kb_id, user_id, file_name, file_type, size_bytes, storage_path) "  # 附加这行文字到当前模板或固定值。
            "VALUES (%s, %s, %s, 'test.txt', 'TXT', 1, %s)"  # 附加这行文字到当前模板或固定值。
        )  # 上下文全部进入后执行下面的步骤。
        with pytest.raises(ForeignKeyViolation), db.transaction():  # 在受控上下文中raises 的结果，退出时自动清理。
            db.execute(insert_doc, (doc_id, kb_id, another_user, str(doc_id)))  # 调用 execute 处理当前值。
        db.execute(insert_doc, (doc_id, kb_id, owner, str(doc_id)))  # 调用 execute 处理当前值。

        insert_job = (  # 保存 insert_job 使用的原始文本模板。
            "INSERT INTO knowledge.ingestion_jobs (doc_id, user_id, chunking, embedding_model) "  # 附加这行文字到当前模板或固定值。
            "VALUES (%s, %s, '{}', %s)"  # 附加这行文字到当前模板或固定值。
        )  # 上下文全部进入后执行下面的步骤。
        with pytest.raises(ForeignKeyViolation), db.transaction():
            db.execute(insert_job, (doc_id, another_user, embedding))
        other_embedding = db.execute(
            "SELECT model_id FROM model_catalog.role_bindings WHERE user_id = %s AND role = 'embedding'",
            (another_user,),
        ).fetchone()[0]
        with pytest.raises(ForeignKeyViolation), db.transaction():
            db.execute(insert_job, (doc_id, owner, other_embedding))
        with pytest.raises(ForeignKeyViolation), db.transaction():
            db.execute("UPDATE knowledge.bases SET embedding_model = %s WHERE id = %s", (other_embedding, kb_id))
        assert other_embedding != embedding
        db.execute(insert_job, (doc_id, owner, embedding))
        with pytest.raises(UniqueViolation), db.transaction():  # 在受控上下文中raises 的结果，退出时自动清理。
            db.execute(insert_job, (doc_id, owner, embedding))  # 调用 execute 处理当前值。

        db.execute("SET CONSTRAINTS ALL DEFERRED")
        db.execute("DELETE FROM identity.users WHERE id = %s", (owner,))
        db.execute("SET CONSTRAINTS ALL IMMEDIATE")  # 调用 execute 处理当前值。
        assert db.execute(  # 验证fetchone 的结果等于有序元组。
            "SELECT count(*) FROM knowledge.ingestion_jobs WHERE doc_id = %s", (doc_id,),  # 使用文档 ID作为当前表达式的输入。
        ).fetchone() == (0,)  # 使用固定值明确本项参数。
        db.rollback()  # 回滚当前事务。


def test_legacy_tokens_cannot_authenticate_against_new_user_ids():  # 验证 legacy tokens cannot authenticate against new user ids 场景。
    old_token = jwt.encode(  # encode 的结果，结果存入old_token。
        {"sub": "1", "exp": datetime.now(timezone.utc) + timedelta(minutes=1)},  # 为调用传入 minutes。
        settings.jwt.secret_key,  # 使用应用配置作为当前表达式的输入。
        algorithm=settings.jwt.algorithm,  # 为调用传入 algorithm。
    )  # 结束 jwt.encode 的参数列表。
    with pytest.raises(UnauthorizedError):  # 在受控上下文中raises 的结果，退出时自动清理。
        decode_access_token(old_token)  # 调用 decode_access_token 处理当前值。
    assert decode_access_token(create_access_token(1, "test", uuid4()))["sub"] == "1"  # 验证decode_access_token 的结果中指定的项等于「1」。


def test_docker_speech_schema_constraints():
    with connect(settings.db.checkpoint_url) as db:
        owner_id = db.execute(
            "INSERT INTO identity.users (username, password_hash) VALUES (%s, 'test') RETURNING id",
            (f"speech_schema_{uuid4().hex}",),
        ).fetchone()[0]
        platform_id = db.execute("SELECT id FROM model_catalog.platforms WHERE provider = 'dashscope' AND user_id = %s", (owner_id,)).fetchone()[0]
        db.execute("SET CONSTRAINTS ALL IMMEDIATE")
        model_id = f"tts_{uuid4().hex}"
        model_sql = """
            INSERT INTO model_catalog.models (id, user_id, display_name, upstream_name, platform_id, kind)
            VALUES (%s, %s, 'Speech schema test', %s, %s, %s)
        """
        db.execute(model_sql, (model_id, owner_id, "cosyvoice-v3.5-flash", platform_id, "tts"))
        db.execute(model_sql, (f"asr_{uuid4().hex}", owner_id, "paraformer-realtime-v2", platform_id, "asr"))
        with pytest.raises(CheckViolation), db.transaction():
            db.execute(model_sql, (f"invalid_{uuid4().hex}", owner_id, "invalid", platform_id, "voice"))

        voice_id = uuid4()
        insert_voice = """
            INSERT INTO identity.voice_profiles (id, user_id, model_id, name, upstream_voice_id, status)
            VALUES (%s, %s, %s, 'Schema voice', 'test-voice', %s)
        """
        db.execute(insert_voice, (voice_id, owner_id, model_id, "ready"))
        with pytest.raises(CheckViolation), db.transaction():
            db.execute(insert_voice, (uuid4(), owner_id, model_id, "invalid"))
        with pytest.raises(ForeignKeyViolation), db.transaction():
            db.execute(insert_voice, (uuid4(), owner_id, f"missing_{uuid4().hex}", "pending"))
        with pytest.raises(ForeignKeyViolation), db.transaction():
            db.execute("DELETE FROM model_catalog.models WHERE id = %s", (model_id,))

        db.execute("DELETE FROM identity.users WHERE id = %s", (owner_id,))
        assert db.execute("SELECT id FROM identity.voice_profiles WHERE id = %s", (voice_id,)).fetchone() is None
        db.execute("DELETE FROM model_catalog.models WHERE id = %s", (model_id,))
        db.rollback()
