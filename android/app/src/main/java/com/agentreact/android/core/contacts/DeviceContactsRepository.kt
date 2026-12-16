package com.agentreact.android.core.contacts

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.provider.ContactsContract
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

data class DeviceContactItem(
    val id: String,
    val displayName: String,
    val phoneNumber: String,
)

data class ParsedOutboundIntent(
    val contactName: String,
    val phoneNumber: String,
    val objective: String,
)

/**
 * 端侧系统通讯录只读仓储与外呼意图纯 JVM 解析器：
 * - 仅在用户主动打开代打电话面板并授予 `READ_CONTACTS` 后按需检索，绝不向服务端上传全量通讯录。
 */
class DeviceContactsRepository(
    private val context: Context,
) {
    fun hasContactsPermission(): Boolean =
        ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.READ_CONTACTS,
        ) == PackageManager.PERMISSION_GRANTED

    suspend fun searchContacts(query: String = "", limit: Int = 40): List<DeviceContactItem> =
        withContext(Dispatchers.IO) {
            if (!hasContactsPermission()) return@withContext emptyList()
            val trimmed = query.trim().lowercase()
            val digitsQuery = trimmed.filter { it.isDigit() }
            val result = mutableListOf<DeviceContactItem>()
            val seen = HashSet<String>()

            val projection = arrayOf(
                ContactsContract.CommonDataKinds.Phone._ID,
                ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME_PRIMARY,
                ContactsContract.CommonDataKinds.Phone.NUMBER,
            )
            runCatching {
                context.contentResolver.query(
                    ContactsContract.CommonDataKinds.Phone.CONTENT_URI,
                    projection,
                    null,
                    null,
                    "${ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME_PRIMARY} ASC",
                )?.use { cursor ->
                    val idIdx = cursor.getColumnIndex(ContactsContract.CommonDataKinds.Phone._ID)
                    val nameIdx = cursor.getColumnIndex(ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME_PRIMARY)
                    val numIdx = cursor.getColumnIndex(ContactsContract.CommonDataKinds.Phone.NUMBER)
                    while (cursor.moveToNext() && result.size < limit) {
                        val rawNum = if (numIdx >= 0) cursor.getString(numIdx).orEmpty() else ""
                        val normalized = normalizePhoneForDial(rawNum)
                        if (normalized.length < 3) continue
                        val name = if (nameIdx >= 0) {
                            cursor.getString(nameIdx).orEmpty().trim()
                        } else {
                            ""
                        }.ifBlank { normalized }

                        if (trimmed.isNotEmpty()) {
                            val nameMatch = name.lowercase().contains(trimmed)
                            val numMatch = digitsQuery.isNotEmpty() && normalized.contains(digitsQuery)
                            if (!nameMatch && !numMatch) continue
                        }

                        val dedupKey = "$name|$normalized"
                        if (!seen.add(dedupKey)) continue
                        val id = if (idIdx >= 0) cursor.getString(idIdx).orEmpty() else dedupKey
                        result.add(
                            DeviceContactItem(
                                id = id,
                                displayName = name,
                                phoneNumber = normalized,
                            ),
                        )
                    }
                }
            }
            result
        }

    companion object {
        private val CALL_TRIGGER_REGEX = Regex(
            """^(?:请|麻烦|帮我|替我|给我)?(?:打个?电话给|打电话联系|致电|拨打|打给|联系一下)\s*([^，,。；;：:\n]+?)(?:[，,。；;：:\s]+(?:说|告诉(?:他|她|对方)?|转告(?:他|她|对方)?|问(?:他|她|对方)?|确认|沟通|让他|让她)?(.+))?$""",
        )

        private val PHONE_EXTRACT_REGEX = Regex("""(\+?\d[\d\s\-]{5,18}\d)""")

        fun normalizePhoneForDial(raw: String): String {
            val sb = StringBuilder()
            raw.trim().forEachIndexed { idx, ch ->
                when {
                    ch.isDigit() -> sb.append(ch)
                    ch == '+' && idx == 0 -> sb.append(ch)
                }
            }
            return sb.toString()
        }

        /**
         * 从自然语言指令中提取外呼意图（纯 JVM 可测）：
         * 例如："帮我打给张师傅，告诉他快递放门口鞋柜上" -> contactName="张师傅", objective="快递放门口鞋柜上"
         */
        fun parseOutboundCallIntent(
            rawText: String,
            contacts: List<DeviceContactItem> = emptyList(),
        ): ParsedOutboundIntent? {
            val text = rawText.trim()
            if (text.length < 4) return null
            val match = CALL_TRIGGER_REGEX.find(text) ?: return null
            val targetRaw = match.groupValues.getOrNull(1)?.trim().orEmpty()
            if (targetRaw.isEmpty()) return null
            val objectiveRaw = match.groupValues.getOrNull(2)?.trim().orEmpty()

            val phoneMatch = PHONE_EXTRACT_REGEX.find(targetRaw)
            if (phoneMatch != null) {
                val phone = normalizePhoneForDial(phoneMatch.groupValues[1])
                val namePart = targetRaw.replace(phoneMatch.groupValues[1], "").trim('(', ')', '（', '）', ' ')
                return ParsedOutboundIntent(
                    contactName = namePart,
                    phoneNumber = phone,
                    objective = objectiveRaw,
                )
            }

            val lowerTarget = targetRaw.lowercase()
            val matchedContact = contacts.firstOrNull { it.displayName.lowercase() == lowerTarget }
                ?: contacts.firstOrNull { it.displayName.lowercase().contains(lowerTarget) }
                ?: contacts.firstOrNull { lowerTarget.contains(it.displayName.lowercase()) && it.displayName.length >= 2 }

            return ParsedOutboundIntent(
                contactName = matchedContact?.displayName ?: targetRaw,
                phoneNumber = matchedContact?.phoneNumber.orEmpty(),
                objective = objectiveRaw,
            )
        }
    }
}
