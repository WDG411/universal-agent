# 在后台消费用户已确认的入库任务。解析产物保留到成功，向量写完后才将父块和就绪状态发布。

import asyncio  # 使用 Python 异步任务与事件循环。
from collections.abc import Awaitable, Callable  # 引入供本文件共用的 Awaitable、Callable。
from datetime import datetime, timezone  # 读取或表示带时间信息的业务值。
from functools import partial  # 引入 partial，供下文使用。
from pathlib import Path  # 以结构化路径访问本地存储。
import shutil  # 引入 shutil，供下文使用。
from threading import Event  # 引入 Event，供下文使用。

from anyio import from_thread  # 引入 from_thread，供下文使用。
from sqlalchemy import text  # 引入 text，供下文使用。

from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.database import engine, open_session  # 打开独立的短生命周期会话。
from app.infra.milvus import get_embedding_store  # 引入 get_embedding_store，供下文使用。

from ..exceptions import DocumentParseError  # 引入 DocumentParseError，供下文使用。
# 引入供本文件共用的 ActiveIngestionStatus、IngestionJob、KnowledgeBase、KnowledgeDocument。
from ..models import ActiveIngestionStatus, IngestionJob, KnowledgeBase, KnowledgeDocument
from ..notifications import notify_ingestion_change  # 引入 notify_ingestion_change，供下文使用。
from ..repository import KnowledgeRepository  # 引入 KnowledgeRepository，供下文使用。
from .chunking import ChunkingConfig  # 引入 ChunkingConfig，供下文使用。
from .locks import INGESTION_LOCK  # 引入 INGESTION_LOCK，供下文使用。
from .parse_checkpoint import ParseCheckpoint, ParsePaused  # 引入供本文件共用的 ParseCheckpoint、ParsePaused。
from .parsers import parse_document_to_markdown  # 引入 parse_document_to_markdown，供下文使用。
from .splitter import ParentChildSplitter  # 引入 ParentChildSplitter，供下文使用。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
_INDEX_BATCH_SIZE = 200  # 设置_INDEX_BATCH_SIZE。


# 步骤切换只写当前尝试的阶段，并触发原来的用户级 SSE 通知。
async def _set_stage(job_id: int, user_id: int, stage: ActiveIngestionStatus) -> None:  # 步骤切换只写当前尝试的阶段，并触发原来的用户级 SSE 通知。
    async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
        # 按尝试 ID 更新阶段，避免重试产生新任务后写回上一条记录。
        job = await session.get(IngestionJob, job_id)  # 等待查找指定键并允许按默认值处理缺失，结果存入job。
        if job is None:  # 仅当条件成立时执行：job指向空值。
            raise RuntimeError("入库任务已不存在")  # 抛出创建 RuntimeError 实例，交由上层处理。

        # 阶段变更属于当前尝试。文档状态可以在整个后台处理中持续为 processing。
        job.status = stage  # 设置job.status。
        if job.started_at is None and stage != "queued":  # 仅当条件成立时执行：job的 started_at指向空值且stage不同于「queued」。
            # 停机回到 queued 后会再次领取同一任务，但记录首次开始时间。
            job.started_at = datetime.now(timezone.utc)  # now 的结果，结果存入job.started_at。
        await notify_ingestion_change(session, user_id)  # 等待notify_ingestion_change 的结果完成。
        await session.commit()  # 等待提交事务并持久化操作完成。


# 同步发布已完成页批次的变更信号。进度计算仍以持久文件为准。
async def _publish_progress(user_id: int) -> None:  # 同步发布已完成页批次的变更信号。进度计算仍以持久文件为准。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            await notify_ingestion_change(session, user_id)  # 等待notify_ingestion_change 的结果完成。
            await session.commit()  # 等待提交事务并持久化操作完成。
    except Exception:  # 捕获Exception并进入恢复或响应处理。
        logger.exception("发布文档页数进度失败", user_id=user_id)  # 记录异常及调用栈。


# 复用检查点正文或解析源文件，按指定模型批量建索引，然后回写父块和文档状态。
async def _index_document(doc: KnowledgeDocument, job: IngestionJob, stop: Event) -> None:  # 复用检查点正文或解析源文件，按指定模型批量建索引，然后回写父块和文档状态。
    source = Path(doc.storage_path)  # 创建 Path 实例，结果存入source。
    # 创建 ParseCheckpoint 实例，结果存入checkpoint。
    checkpoint = ParseCheckpoint(source, stop, partial(from_thread.run, _publish_progress, doc.user_id))
    doc_id = doc.id  # 设置文档 ID。
    vector_filter = f'doc_id == "{doc_id}"'  # 设置vector_filter。
    store = None  # 设置store。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        checkpoint.check_stop()  # 执行 check_stop 步骤。
        # 从入队快照取策略。重建只读取父块并生成子块，无须再次打开原文件。
        config = ChunkingConfig.model_validate(job.chunking)  # 校验并构造数据模型，结果存入执行配置。
        child_parameters = {  # 设置child_parameters。
            "user_id": doc.user_id, "kb_id": doc.kb_id,  # 将账户 ID加入当前映射。
            "child_chunk_size": config.child_chunk_size, "child_chunk_overlap": config.child_chunk_overlap,  # 将child_chunk_size加入当前映射。
        }  # 结束当前键值映射。
        if job.reuse_parent_chunks:  # 仅当条件成立时执行：job的 reuse_parent_chunks。
            await _set_stage(job.id, doc.user_id, "indexing")  # 等待_set_stage 的结果完成。
            async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
                # 等待读取 parent_chunks_for_reindex，结果存入parents。
                parents = await KnowledgeRepository(session).get_parent_chunks_for_reindex(doc_id)
            children = await asyncio.to_thread(ParentChildSplitter.split_children, parents, **child_parameters)  # 等待to_thread 的结果，结果存入children。
        else:  # 处理前述条件未命中的分支。
            await _set_stage(job.id, doc.user_id, "parsing")  # 等待_set_stage 的结果完成。
            # 已保存的 Markdown 可在解析成功且索引失败后复用。
            markdown = await asyncio.to_thread(checkpoint.load_markdown)  # 等待to_thread 的结果，结果存入markdown。
            if markdown is None:  # 仅当条件成立时执行：markdown指向空值。
                markdown = await parse_document_to_markdown(source, checkpoint=checkpoint)  # 等待parse_document_to_markdown 的结果，结果存入markdown。
                await asyncio.to_thread(checkpoint.save_markdown, markdown)  # 等待to_thread 的结果完成。
            checkpoint.check_stop()  # 执行 check_stop 步骤。
            await _set_stage(job.id, doc.user_id, "indexing")  # 等待_set_stage 的结果完成。
            parents, children = await asyncio.to_thread(  # 等待to_thread 的结果，结果存入(parents, children)。
                ParentChildSplitter.split, markdown, doc_id=doc_id,  # 提供文档 ID。
                chunk_strategy=config.chunk_strategy, **child_parameters,  # 为调用传入 解包的附加参数。
            )  # 结束 asyncio.to_thread 的参数列表。
        if not children:  # 仅当条件成立时执行：未满足children。
            raise DocumentParseError("文档没有可入库的正文切片")  # 抛出创建 DocumentParseError 实例，交由上层处理。

        # 按入队时锁定的模型打开索引。先删除同一文档遗留的向量，防止重试后出现重复片段。
        store = await get_embedding_store(job.embedding_model)  # 等待读取 embedding_store，结果存入store。
        await store.delete_by_expr(vector_filter)  # 等待delete_by_expr 的结果完成。
        # 分批控制单次向量化请求的大小，并在每批开始前检查停机信号。
        for start in range(0, len(children), _INDEX_BATCH_SIZE):  # 逐项处理range 的结果中的 start。
            checkpoint.check_stop()  # 执行 check_stop 步骤。
            await store.add_documents(children[start:start + _INDEX_BATCH_SIZE])  # 等待add_documents 的结果完成。

        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            # 按知识库、文档的顺序上锁，与确认入队使用同样的锁顺序。
            kb = await session.get(KnowledgeBase, doc.kb_id, with_for_update=True)  # 等待查找指定键并允许按默认值处理缺失，结果存入kb。
            current = await session.get(KnowledgeDocument, doc_id, with_for_update=True)  # 等待查找指定键并允许按默认值处理缺失，结果存入current。
            current_job = await session.get(IngestionJob, job.id)  # 等待查找指定键并允许按默认值处理缺失，结果存入current_job。
            if kb is None or current is None or current_job is None:  # 仅当条件成立时执行：kb指向空值或current指向空值或current_job指向空值。
                logger.warning("入库完成回写时知识库或文档已不存在，清理孤儿向量", doc_id=str(doc_id))  # 记录需要排查的情况。
                await store.delete_by_expr(vector_filter)  # 等待delete_by_expr 的结果完成。
                return  # 提前退出本步骤并保留既有结果。
            # 父块、片段计数和 ready 状态一起提交。检索使用数据库的 ready 状态校验向量命中。
            await KnowledgeRepository(session).mark_document_ready(  # 等待mark_document_ready 的结果完成。
                doc=current, job=current_job, kb=kb, parent_chunks=parents, child_count=len(children),  # 为调用传入 kb。
            )  # 结束 KnowledgeRepository(session).mark_document_ready 的参数列表。
    # 主动暂停后保留解析检查点，下次继续。若暂停发生在索引阶段，下次写入前会清理半成品向量。
    except ParsePaused:  # 捕获ParsePaused并进入恢复或响应处理。
        await _set_stage(job.id, doc.user_id, "queued")  # 等待_set_stage 的结果完成。
        return  # 提前退出本步骤并保留既有结果。
    except Exception as exc:  # 捕获Exception并进入恢复或响应处理。
        logger.exception("后台文档入库失败", doc_id=str(doc_id))  # 记录异常及调用栈。
        # 失败后尽量清理已写入的向量。清理失败仍继续尝试记录原始失败原因。
        if store is not None:  # 仅当条件成立时执行：store不指向空值。
            try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                await store.delete_by_expr(vector_filter)  # 等待delete_by_expr 的结果完成。
            except Exception:  # 捕获Exception并进入恢复或响应处理。
                logger.exception("清理未完成的文档向量失败", doc_id=str(doc_id))  # 记录异常及调用栈。
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            current = await session.get(KnowledgeDocument, doc_id)  # 等待查找指定键并允许按默认值处理缺失，结果存入current。
            current_job = await session.get(IngestionJob, job.id)  # 等待查找指定键并允许按默认值处理缺失，结果存入current_job。
            # 仅当条件成立时执行：current不指向空值且current_job不指向空值且当前状态等于「processing」。
            if current is not None and current_job is not None and current.status == "processing":
                await KnowledgeRepository(session).mark_document_failed(current, current_job, str(exc))  # 等待mark_document_failed 的结果完成。
        return  # 提前退出本步骤并保留既有结果。
    # 正常完成后丢弃解析缓存。异常或暂停路径保留缓存，供重试使用。
    if not job.reuse_parent_chunks:  # 仅当条件成立时执行：未满足job的 reuse_parent_chunks。
        await asyncio.to_thread(shutil.rmtree, checkpoint.path, ignore_errors=True)  # 等待to_thread 的结果完成。


# 会话级 advisory lock 防止多个 Worker 同时消费队列；锁释放后，未完成尝试仍可重新领取。
# 会话级 advisory lock 防止多个 Worker 同时消费队列；锁释放后，未完成尝试仍可重新领取。
async def _process_next(stop: Event, refresh_catalog: Callable[[], Awaitable[None]]) -> bool:
    # 使用独立连接持有会话锁，OCR 期间无需持有数据库事务。
    async with engine.connect() as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
        acquired = await connection.scalar(  # 等待scalar 的结果，结果存入acquired。
            text("SELECT pg_try_advisory_lock(:key)"), {"key": INGESTION_LOCK},  # 使用text作为当前表达式的输入。
        )  # 结束 connection.scalar 的参数列表。
        await connection.commit()  # 等待提交事务并持久化操作完成。
        if not acquired:  # 仅当条件成立时执行：未满足acquired。
            return False  # 返回假。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
                pending = await KnowledgeRepository(session).next_pending_job()  # 等待next_pending_job 的结果，结果存入尚未处理的中断。
                if pending is None:  # 仅当条件成立时执行：尚未处理的中断指向空值。
                    return False  # 返回假。
                job, doc = pending  # 设置(job, doc)。
                # 后台 OCR 和向量请求不使用查询会话，保留此次任务的已加载字段即可。
                session.expunge(job)  # 调用 expunge 处理当前值。
                session.expunge(doc)  # 调用 expunge 处理当前值。
            # 消费锁持有整个任务，数据库业务事务仅在阶段、结果及通知时短暂开启。
            # 先同步已提交的目录，再打开集合，覆盖模型通知尚未到达当前进程的情况。
            await refresh_catalog()  # 等待refresh_catalog 的结果完成。
            await _index_document(doc, job, stop)  # 等待_index_document 的结果完成。
            return True  # 返回真。
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                await connection.execute(text("SELECT pg_advisory_unlock(:key)"), {"key": INGESTION_LOCK})  # 等待execute 的结果完成。
                await connection.commit()  # 等待提交事务并持久化操作完成。
            except BaseException:  # 捕获BaseException并进入恢复或响应处理。
                # 如果无法确认会话锁已经释放，作废连接，避免它回到连接池后仍持有锁。
                await connection.invalidate()  # 等待invalidate 的结果完成。
                raise  # 保留原异常与调用栈继续向外传播。


# 持续尝试领取任务，无任务时短暂等待；停机让当前任务在安全边界暂停。
async def run_ingestion_worker(stop: Event, refresh_catalog: Callable[[], Awaitable[None]]) -> None:  # 持续尝试领取任务，无任务时短暂等待；停机让当前任务在安全边界暂停。
    while not stop.is_set():  # 继续迭代，直到条件变化：未满足is_set 的结果。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            if await _process_next(stop, refresh_catalog):  # 仅当条件成立时执行：等待_process_next 的结果。
                continue  # 结束当前项的处理并检查下一项。
        except Exception:  # 捕获Exception并进入恢复或响应处理。
            logger.exception("入库队列轮询失败")  # 记录异常及调用栈。
        await asyncio.sleep(1)  # 等待让出事件循环并等待完成。
