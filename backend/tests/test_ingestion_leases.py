# 测试真实 PostgreSQL 的并行领取、文档隔离和过期凭证回收。

from datetime import timedelta  # 将数据库租约调整为已经过期。
from uuid import uuid4  # 每个用例使用无冲突的文档和文件名。

from fastapi.testclient import TestClient  # 使用与生产相同的进程装配。
from sqlalchemy import func, update  # 按数据库时钟模拟异常断开后的租约。
from sqlalchemy.ext.asyncio import AsyncSession  # 验证围栏写入检查。
from psycopg import connect  # 构造持久队列测试数据。
import pytest  # 捕获过期领取错误。

from app.core.config import settings  # 使用隔离测试数据库。
from app.infra.database import engine, open_session  # 并发进程获取独立业务连接。
from app.main import app  # 共享应用的 Windows 异步事件循环。
from app.modules.knowledge.ingestion.queue import LeaseLost, claim, renew, require_lease, unlock_document  # 执行真实领取协议。
from app.modules.knowledge.models import IngestionJob  # 验证存储的领取凭证。


def test_concurrent_jobs_and_expired_lease_recovery() -> None:  # 验证不同文档能并行，同文档回收必须等待锁释放。
    name = f"lease_{uuid4().hex}"  # 测试账号唯一。
    kb_id, first_doc, second_doc = uuid4(), uuid4(), uuid4()  # 两个文档共享同一个知识库。
    with TestClient(app) as client:  # 启动 PostgreSQL 和应用日志配置。
        with connect(settings.db.checkpoint_url) as db:  # 直接构造两份已确认入库文档。
            user_id = db.execute(  # 本用例无需校验密码。
                "INSERT INTO identity.users(username, password_hash) VALUES (%s, 'testing') RETURNING id", (name,),  # 取账号 ID。
            ).fetchone()[0]  # 获取测试用户。
            embedding = db.execute("SELECT model_id FROM model_catalog.role_bindings WHERE user_id = %s AND role = 'embedding'", (user_id,)).fetchone()[0]
            db.execute(  # 使用部署种子的向量模型。
                "INSERT INTO knowledge.bases(id,user_id,name,embedding_model,config) VALUES (%s,%s,'test',%s,'{}')",  # 插入用例所需的模型绑定。
                (kb_id, user_id, embedding),  # 保存知识库和所有者。
            )  # 完成测试知识库。
            for doc_id in (first_doc, second_doc):  # 需要两条不同文档的活跃队列记录。
                db.execute(  # 构造符合状态约束的文档。
                    "INSERT INTO knowledge.documents(id,kb_id,user_id,file_name,file_type,size_bytes,storage_path,status) "  # 指定文档元数据与处理状态。
                    "VALUES (%s,%s,%s,'test.txt','TXT',1,%s,'processing')", (doc_id, kb_id, user_id, str(doc_id)),  # 仅测试队列。
                )  # 保存原文件占位。
                db.execute(  # 让首次领取补齐索引代际。
                    "INSERT INTO knowledge.ingestion_jobs(doc_id, user_id, chunking,embedding_model) VALUES (%s,%s,'{}',%s)",  # 使用默认排队状态。
                    (doc_id, user_id, embedding),  # 两条记录按插入顺序领取。
                )  # 保存任务。

        async def verify() -> None:  # 独立数据库连接模拟三个消费者。
            async with engine.connect() as first, engine.connect() as second, engine.connect() as spare:  # 均持有独立锁生命周期。
                owned, doc = await claim(first)  # 第一个文档由首个消费者持锁。
                assert doc.id == first_doc and await renew(first, owned)  # 真实续租成功。
                async with open_session() as db:  # 人为推进入库尝试的到期时间。
                    await db.execute(  # 模拟心跳无法续期。
                        update(IngestionJob).where(IngestionJob.id == owned.id).values(lease_until=func.now() - timedelta(seconds=1)),  # 只让首个任务租约过期。
                    )  # 新 Worker 可以看到租约已到期。
                    await db.commit()  # 让其他连接看到。
                other, doc2 = await claim(second)  # 第二个槽位绕开尚有文档锁的第一项。
                assert doc2.id == second_doc and other.id != owned.id  # 不同文档独立运行。
                assert await claim(spare) is None  # 仍未释放的文档不被重复执行。
                await unlock_document(first, first_doc)  # 模拟持锁连接退出。
                recovered, _ = await claim(spare)  # 已过期任务可由其他消费者重新领取。
                assert recovered.id == owned.id and recovered.lease_token != owned.lease_token  # 新领取凭证与旧值隔离。
                async with AsyncSession(bind=first) as db:  # 用旧领取验证数据库拒绝发布。
                    with pytest.raises(LeaseLost):  # 同一任务不能用旧持有者覆盖新状态。
                        await require_lease(db, owned)  # 检查终态围栏。
                await unlock_document(second, second_doc)  # 回收测试持有的文档锁。
                await unlock_document(spare, first_doc)  # 清理回收任务的锁。

        try:  # 执行真实运行时队列协议。
            client.portal.call(verify)  # 使用 TestClient 的事件循环。
        finally:  # 测试数据随测试结束清除。
            with connect(settings.db.checkpoint_url) as db:  # 级联删除文档和任务。
                db.execute("DELETE FROM identity.users WHERE id=%s", (user_id,))  # 仅删除本用例的账号。
