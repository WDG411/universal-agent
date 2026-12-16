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

/**
 * 端侧系统通讯录只读仓储：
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
    }
}
