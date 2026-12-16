package com.agentreact.android.voice

/**
 * 纯 JVM PSTN 监看状态归约器（零 Android / LiveKit 依赖，便于单测）：
 * - 统一管理终态保护（`ended` / `failed` / `idle`），防止挂断后网络在途残帧污染字幕流；
 * - 统一本地化结束原因文案，兼容所有后端驱动（蓝牙 HFP、USB 4G 模组、Mock）。
 */
data class PstnReducerState(
    val ui: PstnMonitorUiState,
    val pendingAssistantText: String = "",
    val nextCaptionSeq: Long = 1L,
)

enum class PstnReducerEffect {
    NONE,
    START_CALL_TIMER,
    FINISH_CALL_OVERLAY,
}

data class PstnReduceResult(
    val state: PstnReducerState,
    val effect: PstnReducerEffect = PstnReducerEffect.NONE,
    val finishPhase: String? = null,
    val finishReason: String? = null,
)

object PstnCallStateReducer {
    private const val MAX_CAPTIONS = 40
    private const val MAX_DTMF_HISTORY = 12

    fun isTerminalPhase(phase: String): Boolean =
        phase == "ended" || phase == "failed" || phase == "idle"

    fun humanizeEndReason(reason: String): String = when (reason.trim()) {
        "ai_completed" -> "AI 沟通完毕，已自动礼貌挂机"
        "user_hangup" -> "机主主动挂断"
        "no_answer_or_rejected" -> "对方未接听或拒接"
        "no_answer_timeout" -> "响铃超时无人接听，已自动挂机"
        "carrier_no_answer" -> "运营商提示无人接听/关机/占线，已自动挂机"
        "voicemail" -> "遇到语音信箱或对方 AI 秘书，已自动挂机"
        "remote_or_local_hangup" -> "通话已挂断"
        "max_duration_exceeded" -> "已达 15 分钟安全时长上限"
        "bluetooth_disconnected", "rfcomm_closed" -> "蓝牙连接已断开"
        "livekit_disconnected" -> "实时语音房间连接中断"
        else -> reason.trim()
    }

    fun reduce(
        current: PstnReducerState,
        event: PstnObserverEvent,
        timerRunning: Boolean = false,
    ): PstnReduceResult {
        val phase = current.ui.callPhase
        return when (event) {
            is PstnObserverEvent.Connected -> PstnReduceResult(current)

            is PstnObserverEvent.Disconnected -> {
                if (isTerminalPhase(phase)) {
                    PstnReduceResult(current)
                } else {
                    val reason = event.reason?.takeIf { it.isNotBlank() } ?: "连接已结束"
                    finish(current, finalPhase = "ended", reason = reason)
                }
            }

            is PstnObserverEvent.CallStateChanged -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                val nextPhase = event.state
                if (nextPhase == "ended" || nextPhase == "failed") {
                    finish(current, finalPhase = nextPhase, reason = humanizeEndReason(event.reason))
                } else {
                    val effect = if (nextPhase == "active" && !timerRunning) {
                        PstnReducerEffect.START_CALL_TIMER
                    } else {
                        PstnReducerEffect.NONE
                    }
                    PstnReduceResult(
                        state = current.copy(
                            ui = current.ui.copy(
                                callPhase = nextPhase,
                                humanTakeover = nextPhase == "human_takeover",
                            ),
                        ),
                        effect = effect,
                    )
                }
            }

            is PstnObserverEvent.DtmfSent -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                PstnReduceResult(
                    state = current.copy(
                        ui = current.ui.copy(
                            dtmfHistory = (current.ui.dtmfHistory + event.digit).takeLast(MAX_DTMF_HISTORY),
                        ),
                    ),
                )
            }

            is PstnObserverEvent.WhisperAck -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                val suffix = if (event.speakNow) "（立即转达）" else "（下轮融入）"
                val labelText = "${event.text.trim()}$suffix"
                PstnReduceResult(
                    appendCaption(
                        current = current,
                        speaker = PstnCaptionSpeaker.OWNER_WHISPER,
                        text = labelText,
                    ),
                )
            }

            is PstnObserverEvent.RemoteTranscript -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                val flushed = flushAssistantBuffer(current)
                PstnReduceResult(
                    appendCaption(
                        current = flushed,
                        speaker = PstnCaptionSpeaker.REMOTE,
                        text = event.text,
                    ),
                )
            }

            is PstnObserverEvent.AssistantToken -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                val liveText = current.pendingAssistantText + event.delta
                val list = current.ui.captions.toMutableList()
                val last = list.lastOrNull()
                var nextSeq = current.nextCaptionSeq
                if (last != null && last.speaker == PstnCaptionSpeaker.AI && last.id < 0L) {
                    list[list.lastIndex] = last.copy(text = liveText)
                } else {
                    list.add(
                        PstnCaptionLine(
                            id = -nextSeq,
                            isAi = true,
                            text = liveText,
                            speaker = PstnCaptionSpeaker.AI,
                        ),
                    )
                    nextSeq += 1L
                }
                PstnReduceResult(
                    state = current.copy(
                        ui = current.ui.copy(captions = list.takeLast(MAX_CAPTIONS)),
                        pendingAssistantText = liveText,
                        nextCaptionSeq = nextSeq,
                    ),
                )
            }

            is PstnObserverEvent.TurnStart -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                PstnReduceResult(current.copy(pendingAssistantText = ""))
            }

            is PstnObserverEvent.TurnDone,
            is PstnObserverEvent.HardCancel -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                PstnReduceResult(flushAssistantBuffer(current))
            }

            is PstnObserverEvent.Error -> {
                if (isTerminalPhase(phase)) return PstnReduceResult(current)
                PstnReduceResult(current.copy(ui = current.ui.copy(error = event.message)))
            }
        }
    }

    private fun finish(
        current: PstnReducerState,
        finalPhase: String,
        reason: String,
    ): PstnReduceResult {
        val next = current.copy(
            ui = current.ui.copy(
                callPhase = finalPhase,
                endReason = reason,
                humanTakeover = false,
            ),
            pendingAssistantText = "",
        )
        return PstnReduceResult(
            state = next,
            effect = PstnReducerEffect.FINISH_CALL_OVERLAY,
            finishPhase = finalPhase,
            finishReason = reason,
        )
    }

    private fun flushAssistantBuffer(current: PstnReducerState): PstnReducerState {
        val text = current.pendingAssistantText.trim()
        if (text.isEmpty()) {
            return if (current.pendingAssistantText.isEmpty()) current else current.copy(pendingAssistantText = "")
        }
        val list = current.ui.captions.toMutableList()
        val last = list.lastOrNull()
        val committedId = current.nextCaptionSeq
        if (last != null && last.speaker == PstnCaptionSpeaker.AI && last.id < 0L) {
            list[list.lastIndex] = last.copy(id = committedId, text = text)
        } else {
            list.add(
                PstnCaptionLine(
                    id = committedId,
                    isAi = true,
                    text = text,
                    speaker = PstnCaptionSpeaker.AI,
                ),
            )
        }
        return current.copy(
            ui = current.ui.copy(captions = list.takeLast(MAX_CAPTIONS)),
            pendingAssistantText = "",
            nextCaptionSeq = committedId + 1L,
        )
    }

    private fun appendCaption(
        current: PstnReducerState,
        speaker: PstnCaptionSpeaker,
        text: String,
    ): PstnReducerState {
        val clean = text.trim()
        if (clean.isEmpty()) return current
        val id = current.nextCaptionSeq
        val line = PstnCaptionLine(
            id = id,
            isAi = speaker == PstnCaptionSpeaker.AI,
            text = clean,
            speaker = speaker,
        )
        val nextList = (current.ui.captions + line).takeLast(MAX_CAPTIONS)
        return current.copy(
            ui = current.ui.copy(captions = nextList),
            nextCaptionSeq = id + 1L,
        )
    }
}
