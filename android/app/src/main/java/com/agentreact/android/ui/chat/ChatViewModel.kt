package com.agentreact.android.ui.chat

import com.agentreact.android.core.media.ComposerAttachment
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.ChatResumeRequest
import com.agentreact.android.core.network.ChatStreamRequest
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ResumeDecisionPayload
import com.agentreact.android.core.network.SseFrame
import com.agentreact.android.core.network.ThreadMessageItem
import com.agentreact.android.data.repository.ChatRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import okhttp3.Call
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

sealed interface ChatIntent {
    data object RefreshThreads : ChatIntent
    data object NewChat : ChatIntent
    data class SelectThread(val threadId: String) : ChatIntent
    data object ReloadActiveThread : ChatIntent
    data object LoadThreadState : ChatIntent
    data class RenameThread(val threadId: String, val title: String) : ChatIntent
    data class PinThread(val threadId: String, val pinned: Boolean) : ChatIntent
    data class DeleteThread(val threadId: String) : ChatIntent
    data class SendMessage(
        val text: String,
        val knowledgeBases: List<KnowledgeBaseItem>,
        val attachments: List<ComposerAttachment> = emptyList(),
    ) : ChatIntent
    data object StopStreaming : ChatIntent
    data class ResolveInterrupt(val action: String, val inputText: String?) : ChatIntent
    data class ToggleKnowledgeBase(val kbId: String) : ChatIntent
    data object ClearMountedKnowledgeBases : ChatIntent
    data class SetError(val message: String?) : ChatIntent
}

/**
 * 聊天工作台 UDF 状态管理器：
 * - 统一暴露 [state]（`StateFlow<ChatUiState>`）与单向意图入口 [onIntent]；
 * - 将高频更新的 [diagnosticTurnsByThread] 与 [liveStateJsonByThread] 拆离为独立 `StateFlow`，仅在 Inspector 打开时由 UI 收集；
 * - 管理流式对话、带附件消息装配、HITL 恢复、服务端图状态拉取、异步合规事件订阅与语音通话自动建会话。
 */
class ChatViewModel(
    private val chatRepository: ChatRepository,
    private val prefsProvider: () -> AppPreferences,
    private val scope: CoroutineScope,
    private val mediaRepository: DeviceMediaRepository? = null,
    private val onPersistMountedKbs: (threadId: String, kbIds: Set<String>) -> Unit = { _, _ -> },
    private val onClearMountedKbs: () -> Unit = {},
) {
    private val _state = MutableStateFlow(ChatUiState())
    val state: StateFlow<ChatUiState> = _state.asStateFlow()

    private val _diagnosticTurnsByThread = MutableStateFlow<Map<String, List<DiagnosticTurn>>>(emptyMap())
    val diagnosticTurnsByThread: StateFlow<Map<String, List<DiagnosticTurn>>> = _diagnosticTurnsByThread.asStateFlow()

    private val _liveStateJsonByThread = MutableStateFlow<Map<String, String>>(emptyMap())
    val liveStateJsonByThread: StateFlow<Map<String, String>> = _liveStateJsonByThread.asStateFlow()

    private val mountedKbIdsByThread = mutableMapOf<String, Set<String>>()

    @Volatile
    private var activeChatCall: Call? = null
    @Volatile
    private var activeStreamCanceled: AtomicBoolean? = null
    private var streamJob: Job? = null
    private var complianceSubscriptionJob: Job? = null

    fun onIntent(intent: ChatIntent) {
        when (intent) {
            ChatIntent.RefreshThreads -> refreshThreads()
            ChatIntent.NewChat -> startNewChat()
            is ChatIntent.SelectThread -> selectThread(intent.threadId)
            ChatIntent.ReloadActiveThread -> _state.value.activeThreadId?.let(::loadThreadHistory)
            ChatIntent.LoadThreadState -> _state.value.activeThreadId?.let(::loadThreadState)
            is ChatIntent.RenameThread -> renameThread(intent.threadId, intent.title)
            is ChatIntent.PinThread -> pinThread(intent.threadId, intent.pinned)
            is ChatIntent.DeleteThread -> deleteThread(intent.threadId)
            is ChatIntent.SendMessage -> sendMessage(intent.text, intent.knowledgeBases, intent.attachments)
            ChatIntent.StopStreaming -> stopStreaming()
            is ChatIntent.ResolveInterrupt -> resolveInterrupt(intent.action, intent.inputText)
            is ChatIntent.ToggleKnowledgeBase -> toggleKnowledgeBase(intent.kbId)
            ChatIntent.ClearMountedKnowledgeBases -> clearMountedKnowledgeBases()
            is ChatIntent.SetError -> _state.update { it.copy(streamError = intent.message) }
        }
    }

    fun startComplianceEventSubscription() {
        complianceSubscriptionJob?.cancel()
        if (prefsProvider().accessToken.isBlank()) return
        complianceSubscriptionJob = scope.launch {
            chatRepository.subscribeComplianceEvents().collect { ev ->
                _state.update { current ->
                    ChatStreamReducer.applyAsyncComplianceViolation(current, ev)
                }
            }
        }
    }

    fun stopComplianceEventSubscription() {
        complianceSubscriptionJob?.cancel()
        complianceSubscriptionJob = null
    }

    suspend fun ensureVoiceThread(): String {
        val created = chatRepository.createThread("语音通话")
        _state.update { current ->
            current.copy(
                threads = listOf(created) + current.threads,
                activeThreadId = created.threadId,
            )
        }
        return created.threadId
    }

    fun clearAll() {
        stopComplianceEventSubscription()
        stopStreaming()
        mountedKbIdsByThread.clear()
        onClearMountedKbs()
        _state.value = ChatUiState()
        _diagnosticTurnsByThread.value = emptyMap()
        _liveStateJsonByThread.value = emptyMap()
    }

    private fun toggleKnowledgeBase(kbId: String) {
        _state.update { cur ->
            val next = if (kbId in cur.mountedKbIds) cur.mountedKbIds - kbId else cur.mountedKbIds + kbId
            cur.activeThreadId?.let { tid ->
                if (next.isEmpty()) mountedKbIdsByThread.remove(tid) else mountedKbIdsByThread[tid] = next
                onPersistMountedKbs(tid, next)
            }
            cur.copy(mountedKbIds = next)
        }
    }

    private fun clearMountedKnowledgeBases() {
        _state.update { cur ->
            cur.activeThreadId?.let { tid ->
                mountedKbIdsByThread.remove(tid)
                onPersistMountedKbs(tid, emptySet())
            }
            cur.copy(mountedKbIds = emptySet())
        }
    }

    private fun refreshThreads() {
        if (prefsProvider().accessToken.isBlank()) return
        scope.launch {
            runCatchingCancellable { chatRepository.listThreads() }
                .onSuccess { list -> _state.update { it.copy(threads = list) } }
        }
    }

    private fun startNewChat() {
        stopStreaming()
        _state.update {
            it.copy(
                activeThreadId = null,
                messages = emptyList(),
                pendingInterrupt = null,
                streamError = null,
                mountedKbIds = emptySet(),
            )
        }
    }

    private fun selectThread(threadId: String) {
        stopStreaming()
        val restoredKbs = mountedKbIdsByThread[threadId]
            ?: prefsProvider().mountedKbIdsByThread[threadId].orEmpty().also { persisted ->
                if (persisted.isNotEmpty()) mountedKbIdsByThread[threadId] = persisted
            }
        _state.update {
            it.copy(
                activeThreadId = threadId,
                messages = emptyList(),
                pendingInterrupt = null,
                streamError = null,
                mountedKbIds = restoredKbs,
            )
        }
        loadThreadHistory(threadId)
    }

    private fun loadThreadHistory(threadId: String) {
        scope.launch {
            _state.update { it.copy(isLoadingMessages = true, streamError = null) }
            runCatchingCancellable { chatRepository.fetchThreadMessages(threadId) }
                .onSuccess { resp ->
                    _state.update { cur ->
                        if (cur.activeThreadId == threadId) {
                            cur.copy(
                                messages = resp.messages,
                                pendingInterrupt = resp.pendingInterrupt,
                                isLoadingMessages = false,
                            )
                        } else {
                            cur.copy(isLoadingMessages = false)
                        }
                    }
                }
                .onFailure { err ->
                    _state.update { cur ->
                        if (cur.activeThreadId == threadId) {
                            cur.copy(
                                streamError = "加载历史消息失败：${err.message}",
                                isLoadingMessages = false,
                            )
                        } else {
                            cur.copy(isLoadingMessages = false)
                        }
                    }
                }
        }
    }

    private fun loadThreadState(threadId: String) {
        scope.launch {
            _state.update { it.copy(isLoadingThreadState = true) }
            runCatchingCancellable { chatRepository.fetchThreadStateJson(threadId) }
                .onSuccess { stateJson ->
                    _liveStateJsonByThread.update { it + (threadId to stateJson) }
                    _state.update { it.copy(isLoadingThreadState = false) }
                }
                .onFailure {
                    _state.update { it.copy(isLoadingThreadState = false) }
                }
        }
    }

    private fun recordDiagnosticFrame(
        threadId: String,
        frame: SseFrame,
        prompt: String? = null,
        resumedInterruptId: String? = null,
    ) {
        var latestLiveStateJson: String? = null
        _diagnosticTurnsByThread.update { cur ->
            val currentTurns = cur[threadId].orEmpty()
            val (nextTurns, liveStateJson) = ChatDiagnosticsLog.appendFrame(
                turns = currentTurns,
                frame = frame,
                prompt = prompt,
                resumedInterruptId = resumedInterruptId,
            )
            latestLiveStateJson = liveStateJson
            cur + (threadId to nextTurns)
        }
        latestLiveStateJson?.let { stateJson ->
            _liveStateJsonByThread.update { it + (threadId to stateJson) }
        }
    }

    private fun finishDiagnosticStream(threadId: String) {
        _diagnosticTurnsByThread.update { cur ->
            val currentTurns = cur[threadId] ?: return@update cur
            cur + (threadId to ChatDiagnosticsLog.finishStream(currentTurns))
        }
    }

    private fun renameThread(threadId: String, title: String) {
        scope.launch {
            runCatchingCancellable { chatRepository.renameThread(threadId, title) }.onSuccess { updated ->
                _state.update { cur ->
                    cur.copy(threads = cur.threads.map { if (it.threadId == threadId) updated else it })
                }
            }
        }
    }

    private fun pinThread(threadId: String, pinned: Boolean) {
        scope.launch {
            runCatchingCancellable { chatRepository.pinThread(threadId, pinned) }.onSuccess { updated ->
                _state.update { cur ->
                    cur.copy(threads = cur.threads.map { if (it.threadId == threadId) updated else it })
                }
            }
        }
    }

    private fun deleteThread(threadId: String) {
        scope.launch {
            if (_state.value.activeThreadId == threadId) {
                stopStreaming()
                _state.update {
                    it.copy(
                        activeThreadId = null,
                        messages = emptyList(),
                        pendingInterrupt = null,
                    )
                }
            }
            _state.update { cur ->
                cur.copy(threads = cur.threads.filterNot { it.threadId == threadId })
            }
            _diagnosticTurnsByThread.update { it - threadId }
            _liveStateJsonByThread.update { it - threadId }
            runCatchingCancellable { chatRepository.deleteThread(threadId) }
        }
    }

    private fun sendMessage(
        text: String,
        knowledgeBases: List<KnowledgeBaseItem>,
        attachments: List<ComposerAttachment> = emptyList(),
    ) {
        if (_state.value.isStreaming) return
        activeStreamCanceled?.set(true)
        val streamCanceled = AtomicBoolean(false)
        activeStreamCanceled = streamCanceled
        streamJob?.cancel()
        streamJob = scope.launch {
            _state.update {
                it.copy(isStreaming = true, streamError = null, pendingInterrupt = null)
            }

            var localCall: Call? = null
            try {
                val outgoingText = if (attachments.isEmpty() || mediaRepository == null) {
                    text.trim()
                } else {
                    runCatchingCancellable {
                        mediaRepository.buildOutgoingMessageWithAttachments(
                            userText = text.trim(),
                            attachments = attachments,
                        )
                    }.getOrElse { err ->
                        _state.update {
                            it.copy(streamError = "读取附件失败：${err.message}")
                        }
                        return@launch
                    }.trim()
                }
                if (outgoingText.isBlank()) return@launch

                val targetThreadId = _state.value.activeThreadId ?: runCatchingCancellable {
                    val created = chatRepository.createThread()
                    val currentMounted = _state.value.mountedKbIds
                    if (currentMounted.isNotEmpty()) {
                        mountedKbIdsByThread[created.threadId] = currentMounted
                        onPersistMountedKbs(created.threadId, currentMounted)
                    }
                    _state.update { cur ->
                        cur.copy(
                            threads = listOf(created) + cur.threads,
                            activeThreadId = created.threadId,
                        )
                    }
                    created.threadId
                }.getOrElse { err ->
                    _state.update {
                        it.copy(streamError = "创建会话失败：${err.message}")
                    }
                    return@launch
                }

                val userMsg = ThreadMessageItem(
                    id = "local_user_${UUID.randomUUID()}",
                    role = "user",
                    content = outgoingText,
                )
                val assistantId = "local_assistant_${UUID.randomUUID()}"
                val assistantPlaceholder = ThreadMessageItem(
                    id = assistantId,
                    role = "assistant",
                    content = "",
                )
                _state.update { cur ->
                    cur.copy(messages = cur.messages + userMsg + assistantPlaceholder)
                }

                val currentPrefs = prefsProvider()
                val validKbIds = _state.value.mountedKbIds.filter { id ->
                    knowledgeBases.any { it.kbId == id }
                }
                val validModels = currentPrefs.selectedModels.filterValues { it.isNotBlank() }

                val req = ChatStreamRequest(
                    threadId = targetThreadId,
                    message = outgoingText,
                    kbIds = validKbIds,
                    models = validModels,
                )

                runCatchingCancellable {
                    chatRepository.streamChat(
                        request = req,
                        onCallCreated = { call ->
                            localCall = call
                            if (streamCanceled.get()) {
                                call.cancel()
                            } else {
                                activeChatCall = call
                            }
                        },
                        onRawFrame = { frame ->
                            recordDiagnosticFrame(threadId = targetThreadId, frame = frame, prompt = outgoingText)
                        },
                    ).collect { ev ->
                        _state.update { cur -> ChatStreamReducer.reduce(cur, assistantId, ev) }
                    }
                }.onFailure { err ->
                    if (!streamCanceled.get() && localCall?.isCanceled() != true) {
                        _state.update { it.copy(streamError = "发送失败：${err.message}") }
                    }
                }
                finishDiagnosticStream(targetThreadId)
                refreshThreads()
                syncThreadMessagesIfActive(targetThreadId)
            } finally {
                if (activeStreamCanceled === streamCanceled) {
                    activeStreamCanceled = null
                }
                if (activeChatCall === localCall) {
                    activeChatCall = null
                }
                _state.update { it.copy(isStreaming = false) }
            }
        }
    }

    private fun resolveInterrupt(action: String, inputText: String?) {
        val currentThreadId = _state.value.activeThreadId ?: return
        val interrupt = _state.value.pendingInterrupt ?: return
        if (_state.value.isStreaming) return

        activeStreamCanceled?.set(true)
        val streamCanceled = AtomicBoolean(false)
        activeStreamCanceled = streamCanceled
        streamJob?.cancel()
        streamJob = scope.launch {
            _state.update {
                it.copy(isStreaming = true, streamError = null, pendingInterrupt = null)
            }

            val assistantId = "local_resume_${UUID.randomUUID()}"
            _state.update { cur ->
                cur.copy(messages = cur.messages + ThreadMessageItem(id = assistantId, role = "assistant", content = ""))
            }

            val decision = ResumeDecisionPayload(
                action = action,
                data = if (!inputText.isNullOrBlank()) mapOf("input" to inputText) else emptyMap(),
                reason = if (action == "reject") "用户在移动端拒绝执行" else null,
            )

            var localCall: Call? = null
            try {
                runCatchingCancellable {
                    chatRepository.resumeChat(
                        request = ChatResumeRequest(
                            threadId = currentThreadId,
                            interruptId = interrupt.interruptId,
                            decision = decision,
                        ),
                        onCallCreated = { call ->
                            localCall = call
                            if (streamCanceled.get()) {
                                call.cancel()
                            } else {
                                activeChatCall = call
                            }
                        },
                        onRawFrame = { frame ->
                            recordDiagnosticFrame(
                                threadId = currentThreadId,
                                frame = frame,
                                resumedInterruptId = interrupt.interruptId,
                            )
                        },
                    ).collect { ev ->
                        _state.update { cur -> ChatStreamReducer.reduce(cur, assistantId, ev) }
                    }
                }.onFailure { err ->
                    if (!streamCanceled.get() && localCall?.isCanceled() != true) {
                        _state.update { it.copy(streamError = "恢复执行失败：${err.message}") }
                    }
                }
                finishDiagnosticStream(currentThreadId)
                syncThreadMessagesIfActive(currentThreadId)
            } finally {
                if (activeStreamCanceled === streamCanceled) {
                    activeStreamCanceled = null
                }
                if (activeChatCall === localCall) {
                    activeChatCall = null
                }
                _state.update { it.copy(isStreaming = false) }
            }
        }
    }

    private suspend fun syncThreadMessagesIfActive(threadId: String) {
        if (_state.value.activeThreadId != threadId) return
        runCatchingCancellable { chatRepository.fetchThreadMessages(threadId) }.onSuccess { resp ->
            _state.update { cur ->
                if (cur.activeThreadId == threadId) {
                    cur.copy(messages = resp.messages, pendingInterrupt = resp.pendingInterrupt)
                } else {
                    cur
                }
            }
        }
    }

    private fun stopStreaming() {
        activeStreamCanceled?.set(true)
        activeStreamCanceled = null
        activeChatCall?.cancel()
        activeChatCall = null
        streamJob?.cancel()
        streamJob = null
        _state.update { it.copy(isStreaming = false) }
    }

    private inline fun <T> runCatchingCancellable(block: () -> T): Result<T> =
        try {
            Result.success(block())
        } catch (err: CancellationException) {
            throw err
        } catch (err: Throwable) {
            Result.failure(err)
        }
}
