# 独立消费文档入库队列，支持从 MinIO 或存量本地路径拉取原文件，延续解析检查点和父块写入协议。

import asyncio
import inspect  # 并发消费、等待通知和后台续租。
from collections.abc import Awaitable, Callable  # 类型化传入的模型目录刷新能力。
from contextlib import suppress  # 消费停机时的正常取消。
from functools import partial  # 将文档所有者绑定到解析回调。
from pathlib import Path  # 定位原文件和解析检查点。
import shutil  # 在成功入库后清理解析缓存。
from threading import Event  # 在线程和协程之间传递停止信号。
from uuid import UUID  # 显式表示向量索引代际。

from anyio import from_thread  # 从 MinerU 线程向事件循环发送进度。
from psycopg import AsyncConnection as NotificationConnection  # 接收 PostgreSQL 提交后的唤醒通知。
from sqlalchemy import select  # 查询模型代际和入库状态。
from sqlalchemy.ext.asyncio import AsyncConnection  # 在同一物理连接上持有文档锁和续租。

from app.core.config import settings  # 提供 PostgreSQL 连接配置。
from app.core.crypto import decrypt_key
from app.core.logging import get_logger  # 记录任务阶段与异常。
from app.infra.database import engine, open_session  # 长连接只持锁，业务状态使用短事务。
from app.infra.object_storage import checkpoint_anchor_for_document, get_document_store
from app.modules.models.models import ModelEntry  # 最终提交时核对数据库代际。

from ..exceptions import DocumentParseError  # 将无可用正文转为用户可读失败。
from ..models import IngestionJob, KnowledgeBase, KnowledgeDocument, KnowledgeUserSettings  # 持久化文件和入库状态。
from ..notifications import INGESTION_QUEUE_CHANNEL, notify_ingestion_change, notify_ingestion_queued  # 发布进度和队列通知。
from ..repository import KnowledgeRepository  # 在一个事务中发布文档与任务状态。
from .chunking import ChunkingConfig  # 反序列化已确认的分块策略。
from .parse_checkpoint import ParseCheckpoint, ParsePaused  # 原文解析可恢复并支持协作停机。
from .queue import HEARTBEAT_SECONDS, LeaseLost, claim, renew, require_lease, unlock_document  # 领取和校验文档所有权。
from .strategies import IngestionStrategies, ParentChunk, VectorIndex

logger = get_logger(__name__)  # Worker 专用结构化日志。
_INDEX_BATCH_SIZE = 200  # 限制每次向量请求的数据量。
_IDLE_RECHECK_SECONDS = 10  # 数据库通知断线或租约自然过期时，从持久队列补查。


class GenerationChanged(Exception):  # 已经切换模型代际时保留解析结果并重新排队。
    """本次执行快照指向已被替换的向量索引代际。"""

    def __init__(self, catalog_id: UUID) -> None:  # 携带数据库确认的新代际。
        self.catalog_id = catalog_id  # 继续消费时用它重新打开索引集合。


async def _publish_progress(user_id: int) -> None:  # 解析页数保存在检查点文件中，此处唤醒用户的 SSE。
    try:  # 通知异常不会使已完成的解析批次作废。
        async with open_session() as session:  # 不复用解析线程的连接。
            await notify_ingestion_change(session, user_id)  # 按用户路由通知。
            await session.commit()  # 提交后才发送。
    except Exception:  # 断线重连会重新读取最新文档快照。
        logger.exception("发布文档页数进度失败", user_id=user_id)  # 保留通知失败原因。


async def _set_indexing(job: IngestionJob, user_id: int) -> None:  # 发布从解析进入向量处理的阶段。
    async with open_session() as session:  # 阶段推进只占用短事务。
        current = await require_lease(session, job)  # 确保过期实例无法覆盖新阶段。
        current.status = "indexing"  # 向量化即将开始。
        await notify_ingestion_change(session, user_id)  # 通知用户重新读进度。
        await session.commit()  # 一起提交阶段与通知。


async def _catalog_id(job: IngestionJob) -> UUID:  # 在大批量 I/O 前快速发现模型变更。
    async with open_session() as session:  # 发布最终结果时会再做一次锁内检查。
        await require_lease(session, job, lock=False)  # 读取归属即可，避免延长锁。
        value = await session.scalar(select(ModelEntry.catalog_id).where(ModelEntry.id == job.embedding_model))  # 读取当前代际。
        if value is None:  # 模型不存在时中止。
            raise DocumentParseError("入库任务对应的向量模型不存在")  # 返回可定位错误。
        return value  # 用它与领取快照比较。


async def _reschedule(job: IngestionJob, user_id: int, *, catalog_id: UUID | None = None) -> None:  # 释放领取并唤醒消费者。
    async with open_session() as session:  # 阶段、租约与唤醒作为一次提交。
        current = await require_lease(session, job)  # 仅当前 Worker 有权重新排队。
        current.catalog_id = catalog_id or current.catalog_id  # 代际变化时重定向，主动暂停时沿用原代际。
        current.status = "queued"  # 下次可继续使用解析产物。
        current.lease_token = None  # 清掉领取凭证。
        current.lease_until = None  # 无需等待本次租约自然过期。
        await notify_ingestion_queued(session)  # 提示空闲 Worker 有工作。
        await notify_ingestion_change(session, user_id)  # 同时刷新文档阶段。
        await session.commit()  # 保存重排。


async def _finish(  # 只在租约与模型代际均正确时提交终态。
    doc: KnowledgeDocument,  # 领取时取得的文档身份。
    job: IngestionJob,  # 领取凭证和目标代际。
    *,  # 所有结果都通过可读参数传递。
    parents: list[ParentChunk] | None = None,
    child_count: int = 0,  # 写入当前模型集合的子向量数。
    error: Exception | None = None,  # 可展示的失败原因。
) -> None:  # 持久化后返回。
    async with open_session() as session:  # 最后一次校验与状态提交使用同一事务。
        model = await session.get(ModelEntry, job.embedding_model, with_for_update={"read": True})  # 先锁模型，和管理员同顺序。
        if model is not None and model.catalog_id != job.catalog_id:  # 串行化终态与管理员代际提交。
            raise GenerationChanged(model.catalog_id)  # 老向量未发布为就绪状态。
        kb = await session.get(KnowledgeBase, doc.kb_id, with_for_update=True)  # 再锁知识库，保持现有入库顺序。
        current = await session.get(KnowledgeDocument, doc.id, with_for_update=True)  # 确认可更新文档。
        current_job = await require_lease(session, job)  # 最后锁定当前领取。
        if kb is None or current is None or current.status != "processing":  # 文档状态已不允许发布。
            raise LeaseLost()  # 将外部写入交给同代际后续清理。
        repo = KnowledgeRepository(session)  # 沿用共用的文档终态写入。
        if error is not None:  # 解析或向量化失败。
            await repo.mark_document_failed(current, current_job, str(error))  # 保存错误和阶段。
        else:  # 已完成向量写入。
            await repo.mark_document_ready(  # 在一个提交里使向量与父块可被召回。
                doc=current, job=current_job, kb=kb, parent_chunks=parents or [], child_count=child_count,  # 提交领域结果。
            )  # 结束终态写入。


async def _clean_vectors(store: VectorIndex | None, doc_id: UUID) -> None:
    if store is not None:  # 解析失败时可能还没打开索引。
        try:  # 清理超时不能吞掉入库结论或代际变更。
            await store.clear_document(doc_id)
        except Exception:  # 下次重试同代际时仍会先清理。
            logger.exception("清理文档未提交向量失败", doc_id=str(doc_id))  # 标记需排查的旧索引数据。


async def _resolve_user_mineru_token(user_id: int) -> str:
    """仅读取当前账号加密保存的 MinerU Token，服务端不提供公共凭证。"""
    async with open_session() as session:
        record = await session.get(KnowledgeUserSettings, user_id)
        if record is not None and record.mineru_token_ciphertext:
            return decrypt_key(record.mineru_token_ciphertext).strip()
    return ""


async def _prepare_markdown(
    storage_path: str,
    file_name: str,
    checkpoint: ParseCheckpoint,
    strategies: IngestionStrategies,
    user_id: int,
) -> str:
    markdown = await asyncio.to_thread(checkpoint.load_markdown)
    if markdown is not None:
        return markdown

    raw = await asyncio.to_thread(checkpoint.load_raw_markdown)
    if raw is None:
        mineru_token = await _resolve_user_mineru_token(user_id)
        try:
            async with get_document_store().open_local_copy(storage_path) as source:
                raw = await strategies.parse(source, checkpoint=checkpoint, mineru_token=mineru_token)
        except FileNotFoundError as exc:
            raise DocumentParseError("原始文档文件已丢失，请重新上传") from exc
        if not raw.strip():
            raise DocumentParseError("文档解析结果为空")
        await asyncio.to_thread(checkpoint.save_raw_markdown, raw)
    checkpoint.check_stop()

    display_path = Path(file_name)
    try:
        if strategies.repair_markdown is not None:
            params = inspect.signature(strategies.repair_markdown).parameters
            if "checkpoint" in params:
                markdown = await strategies.repair_markdown(display_path, raw, user_id, checkpoint=checkpoint)
            else:
                markdown = await strategies.repair_markdown(display_path, raw, user_id)
        else:
            markdown = await strategies.normalize_titles(display_path, raw, user_id)
        if not isinstance(markdown, str) or not markdown.strip():
            raise ValueError("解析修复未返回有效正文")
    except ParsePaused:
        raise
    except Exception:
        logger.warning("文档解析 LLM 修复失败，使用已保存的解析原文", file_name=file_name, exc_info=True)
        markdown = raw
    await asyncio.to_thread(checkpoint.save_markdown, markdown)
    return markdown


async def _index_document(
    doc: KnowledgeDocument,
    job: IngestionJob,
    stop: Event,
    refresh_catalog: Callable[[int], Awaitable[None]],
    strategies: IngestionStrategies,
) -> None:
    checkpoint_anchor = checkpoint_anchor_for_document(doc.id, doc.storage_path)
    checkpoint = ParseCheckpoint(checkpoint_anchor, stop, partial(from_thread.run, _publish_progress, doc.user_id))
    store: VectorIndex | None = None
    try:  # 管理特殊的挂起、代际变化和租约失效路径。
        try:  # 将实际文档错误映射到对应任务历史。
            checkpoint.check_stop()  # 停机时不开始新解析。
            config = ChunkingConfig.model_validate(job.chunking)  # 重用确认入库时的设置。
            child_parameters = {  # 正常分块与重建共用同样的输入。
                "user_id": doc.user_id, "kb_id": doc.kb_id,  # 保存检索校验所需的归属。
                "child_chunk_size": config.child_chunk_size, "child_chunk_overlap": config.child_chunk_overlap,  # 应用本次切片策略。
            }  # 完成子块参数。
            if job.reuse_parent_chunks:  # 模型变更引起的重建优先使用原父块。
                async with open_session() as session:  # 读取父块后及时归还连接。
                    parents = await KnowledgeRepository(session).get_parent_chunks_for_reindex(doc.id)  # 恢复已有正文。
                children = await asyncio.to_thread(strategies.chunker.split_children, parents, **child_parameters)
            else:  # 常规入库可复用已经完成的解析检查点。
                await refresh_catalog(doc.user_id)
                markdown = await _prepare_markdown(doc.storage_path, doc.file_name, checkpoint, strategies, doc.user_id)
                checkpoint.check_stop()  # 关停时保留刚完成的正文。
                await _set_indexing(job, doc.user_id)  # 将解析后的阶段推送给页面。
                parents, children = await asyncio.to_thread(  # 对合并后的原文统一切分。
                    strategies.chunker.split, markdown, doc_id=doc.id,
                    chunk_strategy=config.chunk_strategy, **child_parameters,  # 应用确认时的分块参数。
                )  # 完成语义切片。
            if not children:  # 只有可检索内容才允许标记就绪。
                raise DocumentParseError("文档没有可入库的正文切片")  # 给出用户可读原因。
            parent_ids = {parent.id for parent in parents}
            owner = (doc.user_id, doc.kb_id, doc.id)
            if (
                len(parent_ids) != len(parents)
                or any(parent.doc_id != doc.id for parent in parents)
                or any(
                    (child.user_id, child.kb_id, child.doc_id) != owner or child.parent_id not in parent_ids
                    for child in children
                )
            ):
                raise DocumentParseError("分块结果与当前文档或父块归属不匹配")
            generation = await _catalog_id(job)  # 解析完成后先核对是否仍使用目标代际。
            if generation != job.catalog_id:  # 在途文档未包含于管理员的就绪文档重建列表。
                raise GenerationChanged(generation)  # 自己切到新代际并复用解析结果。
            await refresh_catalog(doc.user_id)  # 同步在独立 Worker 进程中的模型目录。
            store = await strategies.open_index(job.embedding_model, generation, doc.user_id)
            if store is None:
                raise GenerationChanged(await _catalog_id(job))
            checkpoint.check_stop()
            await require_current_lease(job)
            await store.clear_document(doc.id)
            for start in range(0, len(children), _INDEX_BATCH_SIZE):  # 分批限制模型请求体。
                checkpoint.check_stop()  # 每一批前检查停机或租约失效信号。
                await require_current_lease(job)  # 陈旧消费者不能继续发出新写入。
                await store.write(children[start:start + _INDEX_BATCH_SIZE])
            await _finish(doc, job, parents=parents, child_count=len(children))  # 用短事务确认代际后发布就绪。
        except (GenerationChanged, ParsePaused, LeaseLost):  # 这些是任务控制状态。
            raise  # 交给外层保留检查点并恢复。
        except Exception as error:  # 解析或索引确实失败。
            logger.exception("后台文档入库失败", doc_id=str(doc.id))  # 保留任务与错误的关联。
            await require_current_lease(job)  # 过期 Writer 不清理可能由新 Worker 使用的集合。
            await _clean_vectors(store, doc.id)
            store = None  # 已清理过的集合无需再次清理。
            await _finish(doc, job, error=error)  # 模型已变更时这里同样会转成重排。
            return  # 失败可由用户重新确认。
    except GenerationChanged as changed:  # 管理员切换可发生在解析或向量写入期间。
        await require_current_lease(job)  # 老 Worker 失去领取后停止清理动作。
        await _clean_vectors(store, doc.id)
        await _reschedule(job, doc.user_id, catalog_id=changed.catalog_id)  # 原任务转向当前代际。
        return  # 已保存的 Markdown 留给下一次领取。
    except ParsePaused:  # 主动停机在页或向量批次边界暂停。
        await _reschedule(job, doc.user_id)  # 安全释放当前领取。
        return  # 保留解析进度供恢复。
    if not job.reuse_parent_chunks:  # 真正发布成功后可删除临时解析产物。
        await asyncio.to_thread(shutil.rmtree, checkpoint.path, ignore_errors=True)  # 删除文件不占用事件循环。


async def require_current_lease(job: IngestionJob) -> None:  # 在较长的向量操作之间验证领取。
    async with open_session() as session:  # 只在检查时使用业务连接。
        await require_lease(session, job, lock=False)  # 读取当前有效状态，不持锁跨越外部请求。


async def _heartbeat(connection: AsyncConnection, job: IngestionJob, stop: Event, job_stop: Event) -> None:  # 长任务每隔一段时间延长领取有效期。
    try:  # 心跳失败使工作流协作退出。
        while not job_stop.is_set():  # 每次领取使用独立停止信号。
            await asyncio.sleep(HEARTBEAT_SECONDS)  # 留出多次续期机会。
            if stop.is_set():  # 独立 Worker 收到停机请求。
                job_stop.set()  # 通知 OCR 和向量批次停止。
            if not await renew(connection, job):  # 在同一持锁连接上续租。
                job_stop.set()  # 过期或已结束的执行无需继续。
    except Exception:  # 连不上数据库时停止继续提交外部请求。
        job_stop.set()  # 在下一安全边界结束执行。
        logger.exception("入库租约续期失败", job_id=job.id)  # 关联可回收任务。


async def _process_next(
    stop: Event, refresh_catalog: Callable[[int], Awaitable[None]], strategies: IngestionStrategies,
) -> bool:
    async with engine.connect() as connection:  # 为文档锁保留连接，长任务期间不打开事务。
        claimed = await claim(connection)  # SKIP LOCKED 在短事务中抢占任务。
        if claimed is None:  # 队列空或全部由其他 Worker 控制。
            return False  # 交给调用方等待提交通知。
        job, doc = claimed  # 取得任务与文档快照。
        job_stop = Event()  # 每份文档独立停止。
        heartbeat = asyncio.create_task(_heartbeat(connection, job, stop, job_stop))  # 与外部工作并行续租。
        try:  # 即使领取失效也释放原连接上的锁。
            await _index_document(doc, job, job_stop, refresh_catalog, strategies)
        except LeaseLost:  # 主动中止的旧执行不覆盖数据库状态。
            logger.info("入库任务失去租约", job_id=job.id)  # 等待有效 Worker 恢复。
        finally:  # 所有退出路径都回收心跳和锁。
            heartbeat.cancel()  # 停止刷新本次租约。
            with suppress(asyncio.CancelledError):  # 停止心跳是正常路径。
                await heartbeat  # 保证持锁连接没有并发语句。
            await unlock_document(connection, doc.id)  # release 之前先结束长任务。
        return True  # 立即检查是否还有其他可执行任务。


async def _listen_for_jobs(wake: asyncio.Event) -> None:  # 在单独连接上接收事务提交后的入队信号。
    while True:  # 数据库重启后自动恢复订阅。
        try:  # 建立监听与轮询相互补充。
            async with await NotificationConnection.connect(  # 监听使用可独立取消的 psycopg 连接。
                settings.db.checkpoint_url, autocommit=True, connect_timeout=5,  # LISTEN 注册立即可见。
            ) as connection:  # 断线或取消时释放连接。
                await connection.execute(f"LISTEN {INGESTION_QUEUE_CHANNEL}")  # 只订阅固定的应用通道。
                wake.set()  # 重连期间可能有遗漏，立即检查持久队列。
                async for _ in connection.notifies():  # 载荷无需包含任务或用户信息。
                    wake.set()  # 唤醒当前进程的空闲消费协程。
        except Exception:  # 轮询仍可回收过期任务。
            logger.warning("入库任务通知连接中断", exc_info=True)  # 记录通知降级。
            await asyncio.sleep(2)  # 防止断线时密集重连。


async def run_ingestion_worker(  # 运行可独立部署的队列消费者。
    stop: Event, refresh_catalog: Callable[[int], Awaitable[None]], *,
    strategies: IngestionStrategies, concurrency: int = 2,
) -> None:  # 停机后调用方关闭进程基础设施。
    wake = asyncio.Event()  # 多条通知可合并为一次队列检查。
    listener = asyncio.create_task(_listen_for_jobs(wake))  # 每个进程共用一条监听连接。

    async def consume() -> None:  # 一个并行文档处理槽。
        while not stop.is_set():  # 停机不再领取新任务。
            wake.clear()  # 先清除历史通知，再查询以避免遗漏新提交。
            try:  # 单条任务异常不会永久停止其他消费者。
                if await _process_next(stop, refresh_catalog, strategies):
                    continue  # 连续领取时无需等待通知。
            except Exception:  # 短暂数据库和存储故障会自动恢复。
                logger.exception("领取或处理入库任务失败")  # 保留失败栈。
            with suppress(TimeoutError):  # 超时作为租约回收和断线兜底。
                await asyncio.wait_for(wake.wait(), _IDLE_RECHECK_SECONDS)  # 有提交时立即醒来。

    try:  # 监听与消费者共用进程生命周期。
        await asyncio.gather(*(consume() for _ in range(concurrency)))  # 文档之间独立推进。
    finally:  # 所有消费者退出后关闭通知连接。
        listener.cancel()  # 结束可能没有任何消息的订阅。
        with suppress(asyncio.CancelledError):  # 通知任务以取消结束。
            await listener  # 等待连接释放。
