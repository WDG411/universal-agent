package com.agentreact.android.ui.chat

import com.agentreact.android.core.network.SseFrame
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.UUID

/**
 * 连续 token SSE 分片的折叠批次（对齐网页端 `features/diagnostics/eventLog.ts`）。
 */
data class DiagnosticTokenBatch(
    val count: Int,
    val messageId: String,
    val content: String,
    val reasoning: String,
    val finished: Boolean = false,
)

/**
 * 单条录制的 SSE 调试事件行。
 */
data class DiagnosticEventRow(
    val id: String,
    val timestamp: String,
    val eventName: String,
    val rawJson: String,
    val tokenBatch: DiagnosticTokenBatch? = null,
)

/**
 * 按对话轮次分组的 SSE 调试记录（支持折叠与展开）。
 */
data class DiagnosticTurn(
    val id: String,
    val title: String,
    val latestRunId: String? = null,
    val rows: List<DiagnosticEventRow> = emptyList(),
)

/**
 * 纯函数 SSE 调试日志归约器（对齐 main 分支 `features/diagnostics/eventLog.ts`）：
 * - 按轮次分组（支持新建对话与 HITL 恢复归并到同一轮次），每个会话最多保留最近 [MAX_TURNS_PER_THREAD] 轮；
 * - 连续 `token` 分片自动合并折叠，合并分支惰性跳过 `formatPrettyJson` 避免无谓序列化开销；
 * - 使用线程安全且零分配的 [DateTimeFormatter] 替代每帧 `SimpleDateFormat`；
 * - 提取 `state_update` 载荷供「图状态」标签页实时展示。
 */
object ChatDiagnosticsLog {
    internal const val MAX_TURNS_PER_THREAD = 20

    private val prettyJson = Json {
        prettyPrint = true
        ignoreUnknownKeys = true
    }

    private val timeFormatter: DateTimeFormatter =
        DateTimeFormatter.ofPattern("HH:mm:ss", Locale.getDefault())

    private fun nowTime(): String = LocalTime.now().format(timeFormatter)

    fun formatPrettyJson(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return ""
        return runCatching {
            val el = prettyJson.parseToJsonElement(trimmed)
            prettyJson.encodeToString(JsonElement.serializer(), el)
        }.getOrDefault(trimmed)
    }

    fun appendFrame(
        turns: List<DiagnosticTurn>,
        frame: SseFrame,
        prompt: String? = null,
        resumedInterruptId: String? = null,
    ): Pair<List<DiagnosticTurn>, String?> {
        val eventName = frame.event.ifBlank { "message" }
        val parsedElement = runCatching { prettyJson.parseToJsonElement(frame.data) }.getOrNull()
        val obj = runCatching { parsedElement?.jsonObject }.getOrNull()
        val timestamp = nowTime()

        val liveStateJson = if (eventName == "state_update") {
            formatElementOrRaw(parsedElement, frame.data)
        } else {
            null
        }

        val runId = obj?.str("run_id")?.takeIf { it.isNotBlank() }
        val shouldStartNewTurn = turns.isEmpty() ||
            (eventName == "run_start" && resumedInterruptId.isNullOrBlank())

        val workingTurns = if (shouldStartNewTurn) {
            val turnTitle = prompt?.trim()?.takeIf { it.isNotBlank() }
                ?.let { if (it.length > 36) "${it.take(36)}…" else it }
                ?: if (!resumedInterruptId.isNullOrBlank()) "恢复中断执行" else "第 ${turns.size + 1} 轮对话"
            turns + DiagnosticTurn(
                id = "turn_${UUID.randomUUID()}",
                title = turnTitle,
                latestRunId = runId,
                rows = emptyList(),
            )
        } else {
            val last = turns.last()
            if (runId != null && last.latestRunId != runId) {
                turns.dropLast(1) + last.copy(latestRunId = runId)
            } else {
                turns
            }
        }

        val targetTurn = workingTurns.last()
        val updatedRows = appendRow(
            rows = targetTurn.rows,
            eventName = eventName,
            timestamp = timestamp,
            rawData = frame.data,
            parsedElement = parsedElement,
            preformattedJson = liveStateJson,
            obj = obj,
        )
        val nextTurns = (workingTurns.dropLast(1) + targetTurn.copy(rows = updatedRows))
            .takeLast(MAX_TURNS_PER_THREAD)
        return nextTurns to liveStateJson
    }

    fun finishStream(turns: List<DiagnosticTurn>): List<DiagnosticTurn> {
        if (turns.isEmpty()) return turns
        val last = turns.last()
        val updatedRows = last.rows.map { row ->
            val batch = row.tokenBatch
            if (batch != null && !batch.finished) {
                row.copy(tokenBatch = batch.copy(finished = true))
            } else {
                row
            }
        }
        return turns.dropLast(1) + last.copy(rows = updatedRows)
    }

    private fun appendRow(
        rows: List<DiagnosticEventRow>,
        eventName: String,
        timestamp: String,
        rawData: String,
        parsedElement: JsonElement?,
        preformattedJson: String?,
        obj: JsonObject?,
    ): List<DiagnosticEventRow> {
        if (eventName == "token") {
            val msgId = obj?.str("message_id").orEmpty()
            val contentDelta = obj?.str("content").orEmpty()
            val reasoningDelta = obj?.str("reasoning").orEmpty()
            val last = rows.lastOrNull()
            val lastBatch = last?.tokenBatch
            if (last != null && last.eventName == "token" && lastBatch != null && !lastBatch.finished) {
                // 连续 token 合并路径跳过 formatPrettyJson，消除高频流式输出时的无效 JSON 重序列化
                val merged = lastBatch.copy(
                    count = lastBatch.count + 1,
                    messageId = lastBatch.messageId.ifBlank { msgId },
                    content = lastBatch.content + contentDelta,
                    reasoning = lastBatch.reasoning + reasoningDelta,
                )
                return rows.dropLast(1) + last.copy(
                    timestamp = timestamp,
                    tokenBatch = merged,
                )
            }
            return rows + DiagnosticEventRow(
                id = "ev_${UUID.randomUUID()}",
                timestamp = timestamp,
                eventName = "token",
                rawJson = preformattedJson ?: formatElementOrRaw(parsedElement, rawData),
                tokenBatch = DiagnosticTokenBatch(
                    count = 1,
                    messageId = msgId,
                    content = contentDelta,
                    reasoning = reasoningDelta,
                    finished = false,
                ),
            )
        }

        // 非 token 事件到来时，先收口上一条未完结的 token 批次
        val closedRows = rows.mapIndexed { idx, row ->
            if (idx == rows.lastIndex && row.tokenBatch != null && !row.tokenBatch.finished) {
                row.copy(tokenBatch = row.tokenBatch.copy(finished = true))
            } else {
                row
            }
        }
        return closedRows + DiagnosticEventRow(
            id = "ev_${UUID.randomUUID()}",
            timestamp = timestamp,
            eventName = eventName,
            rawJson = preformattedJson ?: formatElementOrRaw(parsedElement, rawData),
            tokenBatch = null,
        )
    }

    private fun formatElementOrRaw(parsedElement: JsonElement?, raw: String): String {
        if (parsedElement != null) {
            return runCatching {
                prettyJson.encodeToString(JsonElement.serializer(), parsedElement)
            }.getOrDefault(raw.trim())
        }
        return formatPrettyJson(raw)
    }

    private fun JsonObject.str(key: String): String =
        this[key]?.jsonPrimitive?.contentOrNull ?: ""
}
