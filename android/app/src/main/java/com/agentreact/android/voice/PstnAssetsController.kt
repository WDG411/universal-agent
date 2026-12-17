package com.agentreact.android.voice

import com.agentreact.android.core.contacts.DeviceContactsRepository
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.PstnContactSaveRequest
import com.agentreact.android.core.network.PstnPersona
import com.agentreact.android.core.network.PstnPersonaSaveRequest
import com.agentreact.android.core.network.PstnTemplateSaveRequest
import com.agentreact.android.data.repository.PstnCallRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.launch

/**
 * PSTN 个人资产控制器（从 [PstnCallCoordinator] 解耦）：
 * 专门负责多套分身档案、快捷场景模板、常用联系人专属备注与最近通话列表的加载与增删改。
 */
internal class PstnAssetsController(
    private val repository: PstnCallRepository,
    private val scope: CoroutineScope,
    private val prefsProvider: () -> AppPreferences,
    private val currentState: () -> PstnMonitorUiState,
    private val updateUi: ((PstnMonitorUiState) -> PstnMonitorUiState) -> Unit,
) {
    fun refreshAssets() {
        scope.launch {
            updateUi { it.copy(isLoadingPersona = true) }
            try {
                val personasDeferred = async { runCatching { repository.listPersonas() }.getOrDefault(emptyList()) }
                val templatesDeferred = async { runCatching { repository.listTemplates() }.getOrDefault(emptyList()) }
                val contactsDeferred = async { runCatching { repository.listContacts() }.getOrDefault(emptyList()) }
                val callsDeferred = async { runCatching { repository.listRecentCalls() }.getOrDefault(emptyList()) }

                val loadedPersonas = personasDeferred.await()
                val personas = if (loadedPersonas.isNotEmpty()) {
                    loadedPersonas
                } else {
                    val fallback = runCatching { repository.fetchPersona() }.getOrDefault(PstnPersona())
                    if (fallback.id != null || fallback.selfName.isNotBlank() || fallback.background.isNotBlank()) {
                        listOf(fallback)
                    } else {
                        emptyList()
                    }
                }
                val templates = templatesDeferred.await()
                val contacts = contactsDeferred.await()
                val calls = callsDeferred.await()

                updateUi { cur ->
                    val activePersona = personas.firstOrNull { it.id != null && it.id == cur.selectedPersonaId }
                        ?: personas.firstOrNull { it.isDefault }
                        ?: personas.firstOrNull()
                        ?: cur.persona
                    cur.copy(
                        isLoadingPersona = false,
                        personas = personas,
                        persona = activePersona,
                        selectedPersonaId = activePersona.id,
                        templates = templates,
                        contacts = contacts,
                        recentCalls = calls,
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (_: Exception) {
                updateUi { it.copy(isLoadingPersona = false) }
            }
        }
    }

    fun selectPersona(personaId: String?) {
        val target = currentState().personas.firstOrNull { it.id == personaId } ?: return
        updateUi {
            it.copy(
                persona = target,
                selectedPersonaId = target.id,
                personaStatusMessage = null,
            )
        }
    }

    fun savePersona(
        id: String?,
        name: String,
        selfName: String,
        speakingStyle: String,
        background: String,
        isDefault: Boolean,
    ) {
        val prefs = prefsProvider()
        val cur = currentState().persona
        scope.launch {
            updateUi { it.copy(isSavingPersona = true, personaStatusMessage = null, error = null) }
            try {
                val saved = repository.savePersona(
                    PstnPersonaSaveRequest(
                        id = id?.takeIf { it.isNotBlank() },
                        name = name.trim().ifBlank { "默认分身" },
                        selfName = selfName.trim(),
                        speakingStyle = speakingStyle.trim(),
                        background = background.trim(),
                        defaultVoiceId = prefs.selectedVoiceId.ifBlank { cur.defaultVoiceId },
                        defaultSpeed = prefs.speechSpeed,
                        isDefault = isDefault,
                    ),
                )
                val updatedList = runCatching { repository.listPersonas() }
                    .getOrDefault(
                        currentState().personas
                            .filterNot { it.id != null && it.id == saved.id } + saved,
                    )
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        persona = saved,
                        personas = updatedList,
                        selectedPersonaId = saved.id,
                        personaStatusMessage = "分身「${saved.name}」已保存",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        error = err.message ?: "保存分身档案失败",
                    )
                }
            }
        }
    }

    fun deletePersona(id: String) {
        if (id.isBlank()) return
        scope.launch {
            updateUi { it.copy(isSavingPersona = true, personaStatusMessage = null, error = null) }
            try {
                repository.deletePersona(id)
                val remaining = runCatching { repository.listPersonas() }
                    .getOrDefault(currentState().personas.filterNot { it.id == id })
                val nextActive = remaining.firstOrNull { it.isDefault }
                    ?: remaining.firstOrNull()
                    ?: PstnPersona()
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        personas = remaining,
                        persona = nextActive,
                        selectedPersonaId = nextActive.id,
                        personaStatusMessage = "已删除分身档案",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingPersona = false,
                        error = err.message ?: "删除分身档案失败",
                    )
                }
            }
        }
    }

    fun saveTemplate(
        title: String,
        objectiveTemplate: String,
        openingLineTemplate: String = "",
        extraContext: String = "",
        personaId: String? = null,
        id: String? = null,
    ) {
        val cleanTitle = title.trim()
        val cleanObj = objectiveTemplate.trim()
        if (cleanTitle.isEmpty() || cleanObj.isEmpty()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                val saved = repository.saveTemplate(
                    PstnTemplateSaveRequest(
                        id = id?.takeIf { it.isNotBlank() },
                        title = cleanTitle,
                        objectiveTemplate = cleanObj,
                        openingLineTemplate = openingLineTemplate.trim(),
                        extraContext = extraContext.trim(),
                        personaId = personaId?.takeIf { it.isNotBlank() },
                    ),
                )
                val updated = runCatching { repository.listTemplates() }
                    .getOrDefault((listOf(saved) + currentState().templates).distinctBy { it.id })
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        templates = updated,
                        assetStatusMessage = "已保存场景模板「${saved.title}」",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "保存场景模板失败",
                    )
                }
            }
        }
    }

    fun deleteTemplate(id: String) {
        if (id.isBlank()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                repository.deleteTemplate(id)
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        templates = it.templates.filterNot { t -> t.id == id },
                        assetStatusMessage = "已删除场景模板",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "删除模板失败",
                    )
                }
            }
        }
    }

    fun saveContactNote(
        displayName: String,
        phoneNumber: String,
        relationship: String,
        notes: String,
        preferredPersonaId: String? = null,
        id: String? = null,
        nickname: String = "",
        profileBackground: String = "",
        communicationTips: String = "",
    ) {
        val cleanPhone = DeviceContactsRepository.normalizePhoneForDial(phoneNumber)
        val cleanName = displayName.trim().ifBlank { cleanPhone }
        if (cleanPhone.isEmpty()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                val saved = repository.saveContact(
                    PstnContactSaveRequest(
                        id = id?.takeIf { it.isNotBlank() },
                        displayName = cleanName,
                        phoneNumber = cleanPhone,
                        nickname = nickname.trim(),
                        relationship = relationship.trim(),
                        preferredPersonaId = preferredPersonaId?.takeIf { it.isNotBlank() },
                        profileBackground = profileBackground.trim(),
                        communicationTips = communicationTips.trim(),
                        notes = notes.trim(),
                    ),
                )
                val updated = runCatching { repository.listContacts() }
                    .getOrDefault(
                        listOf(saved) + currentState().contacts.filterNot { it.phoneNumber == saved.phoneNumber },
                    )
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        contacts = updated,
                        assetStatusMessage = "已保存「${saved.displayName}」至常用通讯录",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "保存联系人备注失败",
                    )
                }
            }
        }
    }

    fun deleteContact(id: String) {
        if (id.isBlank()) return
        scope.launch {
            updateUi { it.copy(isSavingAsset = true, assetStatusMessage = null, error = null) }
            try {
                repository.deleteContact(id)
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        contacts = it.contacts.filterNot { c -> c.id == id },
                        assetStatusMessage = "已删除常用联系人",
                    )
                }
            } catch (err: CancellationException) {
                throw err
            } catch (err: Exception) {
                updateUi {
                    it.copy(
                        isSavingAsset = false,
                        error = err.message ?: "删除联系人失败",
                    )
                }
            }
        }
    }
}
