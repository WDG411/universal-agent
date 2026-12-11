package com.agentreact.android.ui.chat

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
    ) : ChatIntent
    data object StopStreaming : ChatIntent
    data class ResolveInterrupt(val action: String, val inputText: String?) : ChatIntent
    data class SetError(val message: String?) : ChatIntent
}

/**
 * 聊天工作台 UDF 状态管理器：
 * - 统一暴露 [state]（`StateFlow<ChatUiState>`）与单向意图入口 [onIntent]；
 * - 管理流式对话、HITL 恢复、SSE 调试事件采集、服务端图状态拉取、异步合规事件订阅与语音通话自动建会话。
 */
class ChatViewModel(
    private val chatRepository: ChatRepository,
    private val prefsProvider: () -> AppPreferences,
    private val scope: CoroutineScope,
) {
    private val _state = MutableStateFlow(ChatUiState())
    val state: StateFlow<ChatUiState> = _state.asStateFlow()

    @Volatile
    private var activeChatCall: Call? = null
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
            is ChatIntent.SendMessage -> sendMessage(intent.text, intent.knowledgeBases)
            ChatIntent.StopStreaming -> stopStreaming()
            is ChatIntent.ResolveInterrupt -> resolveInterrupt(intent.action, intent.inputText)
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
        _state.value = ChatUiState()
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
            )
        }
    }

    private fun selectThread(threadId: String) {
        stopStreaming()
        _state.update {
            it.copy(
                activeThreadId = threadId,
                messages = emptyList(),
                pendingInterrupt = null,
                streamError = null,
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
                    _state.update { cur ->
                        cur.copy(
                            liveStateJsonByThread = cur.liveStateJsonByThread + (threadId to stateJson),
                            isLoadingThreadState = false,
                        )
                    }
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
        _state.update { cur ->
            val currentTurns = cur.diagnosticTurnsByThread[threadId].orEmpty()
            val (nextTurns, liveStateJson) = ChatDiagnosticsLog.appendFrame(
                turns = currentTurns,
                frame = frame,
                prompt = prompt,
                resumedInterruptId = resumedInterruptId,
            )
            val nextStates = if (liveStateJson != null) {
                cur.liveStateJsonByThread + (threadId to liveStateJson)
            } else {
                cur.liveStateJsonByThread
            }
            cur.copy(
                diagnosticTurnsByThread = cur.diagnosticTurnsByThread + (threadId to nextTurns),
                liveStateJsonByThread = nextStates,
            )
        }
    }

    private fun finishDiagnosticStream(threadId: String) {
        _state.update { cur ->
            val currentTurns = cur.diagnosticTurnsByThread[threadId] ?: return@update cur
            cur.copy(
                diagnosticTurnsByThread = cur.diagnosticTurnsByThread + (threadId to ChatDiagnosticsLog.finishStream(currentTurns)),
            )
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
                cur.copy(
                    threads = cur.threads.filterNot { it.threadId == threadId },
                    diagnosticTurnsByThread = cur.diagnosticTurnsByThread - threadId,
                    liveStateJsonByThread = cur.liveStateJsonByThread - threadId,
                )
            }
            runCatchingCancellable { chatRepository.deleteThread(threadId) }
        }
    }

    private fun sendMessage(text: String, knowledgeBases: List<KnowledgeBaseItem>) {
        if (_state.value.isStreaming) return
        streamJob?.cancel()
        streamJob = scope.launch {
            _state.update {
                it.copy(isStreaming = true, streamError = null, pendingInterrupt = null)
            }

            val targetThreadId = _state.value.activeThreadId ?: runCatchingCancellable {
                val created = chatRepository.createThread()
                _state.update { cur ->
                    cur.copy(
                        threads = listOf(created) + cur.threads,
                        activeThreadId = created.threadId,
                    )
                }
                created.threadId
            }.getOrElse { err ->
                _state.update {
                    it.copy(streamError = "创建会话失败：${err.message}", isStreaming = false)
                }
                return@launch
            }

            val userMsg = ThreadMessageItem(
                id = "local_user_${UUID.randomUUID()}",
                role = "user",
                content = text,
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
            val validKbIds = currentPrefs.mountedKbIds.filter { id ->
                knowledgeBases.any { it.kbId == id }
            }
            val validModels = currentPrefs.selectedModels.filterValues { it.isNotBlank() }

            val req = ChatStreamRequest(
                threadId = targetThreadId,
                message = text,
                kbIds = validKbIds,
                models = validModels,
            )

            try {
                runCatchingCancellable {
                    chatRepository.streamChat(
                        request = req,
                        onCallCreated = { call -> activeChatCall = call },
                        onRawFrame = { frame ->
                            recordDiagnosticFrame(threadId = targetThreadId, frame = frame, prompt = text)
                        },
                    ).collect { ev ->
                        _state.update { cur -> ChatStreamReducer.reduce(cur, assistantId, ev) }
                    }
                }.onFailure { err ->
                    if (activeChatCall?.isCanceled() != true) {
                        _state.update { it.copy(streamError = "发送失败：${err.message}") }
                    }
                }
                finishDiagnosticStream(targetThreadId)
                refreshThreads()
                syncThreadMessagesIfActive(targetThreadId)
            } finally {
                activeChatCall = null
                _state.update { it.copy(isStreaming = false) }
            }
        }
    }

    private fun resolveInterrupt(action: String, inputText: String?) {
        val currentThreadId = _state.value.activeThreadId ?: return
        val interrupt = _state.value.pendingInterrupt ?: return
        if (_state.value.isStreaming) return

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

            try {
                runCatchingCancellable {
                    chatRepository.resumeChat(
                        request = ChatResumeRequest(
                            threadId = currentThreadId,
                            interruptId = interrupt.interruptId,
                            decision = decision,
                        ),
                        onCallCreated = { call -> activeChatCall = call },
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
                    if (activeChatCall?.isCanceled() != true) {
                        _state.update { it.copy(streamError = "恢复执行失败：${err.message}") }
                    }
                }
                finishDiagnosticStream(currentThreadId)
                syncThreadMessagesIfActive(currentThreadId)
            } finally {
                activeChatCall = null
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
