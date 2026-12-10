package com.agentreact.android.core.media

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.util.LruCache
import android.util.Size
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID

data class ComposerAttachment(
    val id: String = UUID.randomUUID().toString(),
    val uri: Uri,
    val displayName: String,
    val mimeType: String,
    val sizeBytes: Long,
    val isImage: Boolean,
) {
    fun toDescriptor(): AttachmentDescriptor = AttachmentDescriptor(
        displayName = displayName,
        mimeType = mimeType,
        sizeBytes = sizeBytes,
        isImage = isImage,
    )
}

data class GalleryPhotoItem(
    val id: Long,
    val uri: Uri,
    val displayName: String,
    val mimeType: String,
    val sizeBytes: Long,
)

data class ResolvedUploadFile(
    val fileName: String,
    val mimeType: String,
    val bytes: ByteArray,
)

/**
 * 设备媒体与文件访问仓储：
 * - 统一收口 MediaStore 相册查询、Android 13/14 权限判定、ContentResolver URI 元数据与字节流读取、
 *   FileProvider 拍照临时 URI 与带内存上限的缩略图缓存；
 * - 供聊天附件托盘（ComposerAttachmentTray）与知识库文档上传（KnowledgeScreen）复用，消除重复实现。
 */
class DeviceMediaRepository(
    private val context: Context,
) {
    // 基于字节估算的内存受控缩略图缓存（上限 16MB），避免多图滑动导致 OOM
    private val thumbnailCache = object : LruCache<String, ImageBitmap>(16 * 1024 * 1024) {
        override fun sizeOf(key: String, value: ImageBitmap): Int {
            return (value.width * value.height * 4).coerceAtLeast(1024)
        }
    }

    fun hasGalleryReadPermission(): Boolean = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> {
            ContextCompat.checkSelfPermission(context, Manifest.permission.READ_MEDIA_IMAGES) == PackageManager.PERMISSION_GRANTED ||
                ContextCompat.checkSelfPermission(context, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) == PackageManager.PERMISSION_GRANTED
        }
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> {
            ContextCompat.checkSelfPermission(context, Manifest.permission.READ_MEDIA_IMAGES) == PackageManager.PERMISSION_GRANTED
        }
        else -> {
            ContextCompat.checkSelfPermission(context, Manifest.permission.READ_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED
        }
    }

    fun galleryPermissionsToRequest(): Array<String> = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> arrayOf(
            Manifest.permission.READ_MEDIA_IMAGES,
            Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
        )
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> arrayOf(
            Manifest.permission.READ_MEDIA_IMAGES,
        )
        else -> arrayOf(
            Manifest.permission.READ_EXTERNAL_STORAGE,
        )
    }

    fun resolveUriAttachment(uri: Uri, forceImage: Boolean = false): ComposerAttachment {
        val resolver = context.contentResolver
        var name = uri.lastPathSegment?.substringAfterLast('/') ?: "未命名文件"
        var size = 0L
        runCatching {
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val nameIdx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    val sizeIdx = c.getColumnIndex(OpenableColumns.SIZE)
                    if (nameIdx >= 0 && !c.isNull(nameIdx)) {
                        name = c.getString(nameIdx)
                    }
                    if (sizeIdx >= 0 && !c.isNull(sizeIdx)) {
                        size = c.getLong(sizeIdx)
                    }
                }
            }
        }
        val mime = resolver.getType(uri) ?: if (forceImage) "image/jpeg" else "application/octet-stream"
        val isImage = forceImage || mime.startsWith("image/", ignoreCase = true)
        return ComposerAttachment(
            uri = uri,
            displayName = name,
            mimeType = mime,
            sizeBytes = size,
            isImage = isImage,
        )
    }

    suspend fun readUploadFile(uri: Uri): ResolvedUploadFile = withContext(Dispatchers.IO) {
        val meta = resolveUriAttachment(uri, forceImage = false)
        val data = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
            ?: throw IllegalStateException("无法读取所选文件")
        ResolvedUploadFile(
            fileName = meta.displayName.ifBlank { "document.bin" },
            mimeType = meta.mimeType,
            bytes = data,
        )
    }

    suspend fun queryDevicePhotos(limit: Int = 500): List<GalleryPhotoItem> = withContext(Dispatchers.IO) {
        val result = mutableListOf<GalleryPhotoItem>()
        val projection = arrayOf(
            MediaStore.Images.Media._ID,
            MediaStore.Images.Media.DISPLAY_NAME,
            MediaStore.Images.Media.MIME_TYPE,
            MediaStore.Images.Media.SIZE,
        )
        runCatching {
            context.contentResolver.query(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                projection,
                null,
                null,
                "${MediaStore.Images.Media.DATE_MODIFIED} DESC",
            )?.use { cursor ->
                val idCol = cursor.getColumnIndexOrThrow(MediaStore.Images.Media._ID)
                val nameCol = cursor.getColumnIndex(MediaStore.Images.Media.DISPLAY_NAME)
                val mimeCol = cursor.getColumnIndex(MediaStore.Images.Media.MIME_TYPE)
                val sizeCol = cursor.getColumnIndex(MediaStore.Images.Media.SIZE)
                while (cursor.moveToNext() && result.size < limit) {
                    val id = cursor.getLong(idCol)
                    val uri = ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id)
                    val name = if (nameCol >= 0 && !cursor.isNull(nameCol)) cursor.getString(nameCol) else "IMG_$id.jpg"
                    val mime = if (mimeCol >= 0 && !cursor.isNull(mimeCol)) cursor.getString(mimeCol) else "image/jpeg"
                    val size = if (sizeCol >= 0 && !cursor.isNull(sizeCol)) cursor.getLong(sizeCol) else 0L
                    result.add(GalleryPhotoItem(id, uri, name, mime, size))
                }
            }
        }
        result
    }

    fun createTempCameraUri(): Uri {
        val dir = File(context.cacheDir, "captures").apply { mkdirs() }
        val file = File(dir, "capture_${System.currentTimeMillis()}.jpg")
        return FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
    }

    suspend fun loadThumbnail(uri: Uri, sizePx: Int = 240): ImageBitmap? {
        val cacheKey = "${uri}_$sizePx"
        thumbnailCache.get(cacheKey)?.let { return it }
        return withContext(Dispatchers.IO) {
            val bmp: Bitmap? = runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    context.contentResolver.loadThumbnail(uri, Size(sizePx, sizePx), null)
                } else {
                    decodeSampledBitmap(uri, sizePx)
                }
            }.getOrNull() ?: runCatching {
                decodeSampledBitmap(uri, sizePx)
            }.getOrNull()

            bmp?.asImageBitmap()?.also { thumbnailCache.put(cacheKey, it) }
        }
    }

    fun clearThumbnailCache() {
        thumbnailCache.evictAll()
    }

    suspend fun buildOutgoingMessageWithAttachments(
        userText: String,
        attachments: List<ComposerAttachment>,
    ): String = withContext(Dispatchers.IO) {
        if (attachments.isEmpty()) return@withContext userText.trim()
        val descriptorToUri = attachments.associate { it.toDescriptor() to it.uri }
        val descriptors = attachments.map { it.toDescriptor() }
        AttachmentMessageComposer.composeOutgoingMessage(
            userText = userText,
            attachments = descriptors,
        ) { descriptor, maxChars ->
            val uri = descriptorToUri[descriptor] ?: return@composeOutgoingMessage null
            runCatching {
                context.contentResolver.openInputStream(uri)?.bufferedReader(Charsets.UTF_8)?.use { reader ->
                    val buf = CharArray(maxChars)
                    val read = reader.read(buf)
                    if (read > 0) String(buf, 0, read) else ""
                }
            }.getOrNull()
        }
    }

    private fun decodeSampledBitmap(uri: Uri, reqSize: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { stream ->
            BitmapFactory.decodeStream(stream, null, bounds)
        }
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (bounds.outWidth / sample > reqSize * 2 || bounds.outHeight / sample > reqSize * 2) {
            sample *= 2
        }
        val opts = BitmapFactory.Options().apply { inSampleSize = sample }
        return context.contentResolver.openInputStream(uri)?.use { stream ->
            BitmapFactory.decodeStream(stream, null, opts)
        }
    }
}
