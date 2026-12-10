package com.agentreact.android.ui.chat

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
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.Call
import androidx.compose.material.icons.rounded.PhotoCamera
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.agentreact.android.ui.theme.FlTonalCard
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
)

private data class GalleryPhotoItem(
    val id: Long,
    val uri: Uri,
    val displayName: String,
    val mimeType: String,
    val sizeBytes: Long,
)

private val thumbnailCache = object : LruCache<String, ImageBitmap>(80) {}

internal fun formatAttachmentSize(bytes: Long): String {
    if (bytes <= 0L) return ""
    return when {
        bytes < 1024L -> "${bytes} B"
        bytes < 1024L * 1024L -> "${"%.1f".format(bytes / 1024f)} KB"
        else -> "${"%.1f".format(bytes / 1024f / 1024f)} MB"
    }
}

internal fun resolveUriAttachment(context: Context, uri: Uri, forceImage: Boolean = false): ComposerAttachment {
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

internal suspend fun loadAttachmentThumbnail(context: Context, uri: Uri, sizePx: Int = 240): ImageBitmap? {
    val cacheKey = "${uri}_$sizePx"
    thumbnailCache.get(cacheKey)?.let { return it }
    return withContext(Dispatchers.IO) {
        val bmp: Bitmap? = runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                context.contentResolver.loadThumbnail(uri, Size(sizePx, sizePx), null)
            } else {
                decodeSampledBitmap(context, uri, sizePx)
            }
        }.getOrNull() ?: runCatching {
            decodeSampledBitmap(context, uri, sizePx)
        }.getOrNull()

        bmp?.asImageBitmap()?.also { thumbnailCache.put(cacheKey, it) }
    }
}

private fun decodeSampledBitmap(context: Context, uri: Uri, reqSize: Int): Bitmap? {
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

private val TEXT_LIKE_EXTENSIONS = setOf(
    "txt", "md", "markdown", "json", "csv", "tsv", "log", "xml", "yaml", "yml",
    "toml", "ini", "conf", "py", "kt", "kts", "java", "js", "jsx", "ts", "tsx",
    "html", "htm", "css", "scss", "sql", "sh", "bash", "c", "cpp", "h", "hpp",
    "go", "rs", "rb", "php", "swift",
)

internal suspend fun buildOutgoingMessageWithAttachments(
    context: Context,
    userText: String,
    attachments: List<ComposerAttachment>,
): String = withContext(Dispatchers.IO) {
    if (attachments.isEmpty()) return@withContext userText.trim()
    val parts = mutableListOf<String>()
    val trimmed = userText.trim()
    if (trimmed.isNotEmpty()) {
        parts.add(trimmed)
    }

    var remainingBudget = 12_000
    attachments.forEach { att ->
        val sizeStr = formatAttachmentSize(att.sizeBytes).let { if (it.isNotBlank()) " ($it)" else "" }
        val ext = att.displayName.substringAfterLast('.', "").lowercase()
        val isTextFile = !att.isImage && (
            att.mimeType.startsWith("text/", ignoreCase = true) ||
                att.mimeType in setOf("application/json", "application/xml", "application/javascript") ||
                ext in TEXT_LIKE_EXTENSIONS
            )

        if (isTextFile && remainingBudget > 256) {
            val content = runCatching {
                context.contentResolver.openInputStream(att.uri)?.bufferedReader(Charsets.UTF_8)?.use { reader ->
                    val buf = CharArray(remainingBudget)
                    val read = reader.read(buf)
                    if (read > 0) String(buf, 0, read) else ""
                }
            }.getOrNull().orEmpty()

            if (content.isNotBlank()) {
                val truncated = content.length >= remainingBudget
                remainingBudget = (remainingBudget - content.length).coerceAtLeast(0)
                val suffix = if (truncated) "\n…（文件内容已截断）" else ""
                parts.add("【附件文件：${att.displayName}$sizeStr】\n```\n$content$suffix\n```")
            } else {
                parts.add("【已附加文件：${att.displayName}$sizeStr】")
            }
        } else if (att.isImage) {
            parts.add("【已附加图片：${att.displayName}$sizeStr】")
        } else {
            parts.add("【已附加文件：${att.displayName}$sizeStr】")
        }
    }

    parts.joinToString("\n\n").take(15_800)
}

private fun hasGalleryReadPermission(context: Context): Boolean {
    return when {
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
}

private fun galleryPermissionsToRequest(): Array<String> = when {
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

private suspend fun queryDevicePhotos(context: Context, limit: Int = 500): List<GalleryPhotoItem> =
    withContext(Dispatchers.IO) {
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

private fun createTempCameraUri(context: Context): Uri {
    val dir = File(context.cacheDir, "captures").apply { mkdirs() }
    val file = File(dir, "capture_${System.currentTimeMillis()}.jpg")
    return FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
}

/**
 * 紧贴输入框下方的内联扩展托盘（不遮挡输入框）：
 * - 顶部四宫格：知识库 / 打电话 / 文件 / 拍照
 * - 下方 4 列相册照片：点击即实时同步到上方输入框预览条，无需额外点「添加」；选完可直接点输入框打字或发送
 * - 向上滑动手势或上滑相册区域平滑展开至近全屏浏览全部照片，下滑自动收起
 */
@Composable
fun ComposerAttachmentTray(
    mountedKbCount: Int,
    pendingAttachments: List<ComposerAttachment>,
    onClose: () -> Unit,
    onOpenKnowledgeBase: () -> Unit,
    onStartVoiceCall: () -> Unit,
    onToggleAttachment: (ComposerAttachment) -> Unit,
    onAddAttachments: (List<ComposerAttachment>) -> Unit,
) {
    val context = LocalContext.current
    val screenHeightDp = LocalConfiguration.current.screenHeightDp
    val collapsedHeight = 310.dp
    val expandedHeight = (screenHeightDp * 0.68f).dp.coerceAtLeast(440.dp)

    var trayExpanded by remember { mutableStateOf(false) }
    var dragAccumulator by remember { mutableFloatStateOf(0f) }
    val animatedHeight by animateDpAsState(
        targetValue = if (trayExpanded) expandedHeight else collapsedHeight,
        label = "attachment_tray_height",
    )

    var galleryGranted by remember { mutableStateOf(hasGalleryReadPermission(context)) }
    var photos by remember { mutableStateOf<List<GalleryPhotoItem>>(emptyList()) }
    var loadingPhotos by remember { mutableStateOf(false) }
    var pendingCameraUri by remember { mutableStateOf<Uri?>(null) }
    val gridState = rememberLazyGridState()

    val galleryPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestMultiplePermissions(),
    ) { _ ->
        galleryGranted = hasGalleryReadPermission(context)
    }

    val takePictureLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.TakePicture(),
    ) { success ->
        val captured = pendingCameraUri
        pendingCameraUri = null
        if (success && captured != null) {
            onAddAttachments(listOf(resolveUriAttachment(context, captured, forceImage = true)))
        }
    }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            val uri = createTempCameraUri(context)
            pendingCameraUri = uri
            takePictureLauncher.launch(uri)
        }
    }

    val documentPickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isNotEmpty()) {
            onAddAttachments(uris.map { resolveUriAttachment(context, it, forceImage = false) })
        }
    }

    val systemPhotoPickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickMultipleVisualMedia(maxItems = 9),
    ) { uris ->
        if (uris.isNotEmpty()) {
            onAddAttachments(uris.map { resolveUriAttachment(context, it, forceImage = true) })
        }
    }

    LaunchedEffect(galleryGranted) {
        if (galleryGranted) {
            loadingPhotos = true
            photos = queryDevicePhotos(context)
            loadingPhotos = false
        }
    }

    val gridNestedScroll = remember(gridState) {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                if (!trayExpanded && available.y < -12f) {
                    trayExpanded = true
                    return Offset(0f, available.y)
                }
                if (
                    trayExpanded &&
                    available.y > 24f &&
                    gridState.firstVisibleItemIndex == 0 &&
                    gridState.firstVisibleItemScrollOffset == 0
                ) {
                    trayExpanded = false
                    return Offset(0f, available.y)
                }
                return Offset.Zero
            }
        }
    }

    val selectedUriOrder = remember(pendingAttachments) {
        pendingAttachments.map { it.uri }
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(animatedHeight)
            .padding(top = 6.dp),
    ) {
        // 顶部拖拽条：支持上滑展开全部照片 / 下滑收起或关闭
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .draggable(
                    orientation = Orientation.Vertical,
                    state = rememberDraggableState { delta -> dragAccumulator += delta },
                    onDragStarted = { dragAccumulator = 0f },
                    onDragStopped = {
                        when {
                            dragAccumulator < -45f -> trayExpanded = true
                            dragAccumulator > 65f -> {
                                if (trayExpanded) trayExpanded = false else onClose()
                            }
                        }
                        dragAccumulator = 0f
                    },
                )
                .clickable { trayExpanded = !trayExpanded }
                .padding(vertical = 6.dp),
            contentAlignment = Alignment.Center,
        ) {
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.28f),
                modifier = Modifier
                    .width(36.dp)
                    .height(4.dp),
            ) {}
        }

        // 四宫格快捷操作：知识库 / 打电话 / 文件 / 拍照
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            AttachmentActionTile(
                icon = Icons.AutoMirrored.Rounded.MenuBook,
                label = "知识库",
                badge = if (mountedKbCount > 0) "$mountedKbCount" else null,
                containerColor = if (mountedKbCount > 0) {
                    MaterialTheme.colorScheme.primaryContainer
                } else {
                    MaterialTheme.colorScheme.surfaceContainerHigh
                },
                iconTint = if (mountedKbCount > 0) {
                    MaterialTheme.colorScheme.onPrimaryContainer
                } else {
                    MaterialTheme.colorScheme.primary
                },
                onClick = {
                    onClose()
                    onOpenKnowledgeBase()
                },
                modifier = Modifier.weight(1f),
            )
            AttachmentActionTile(
                icon = Icons.Rounded.Call,
                label = "打电话",
                containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                iconTint = MaterialTheme.colorScheme.primary,
                onClick = {
                    onClose()
                    onStartVoiceCall()
                },
                modifier = Modifier.weight(1f),
            )
            AttachmentActionTile(
                icon = Icons.Rounded.AttachFile,
                label = "文件",
                containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                iconTint = MaterialTheme.colorScheme.primary,
                onClick = {
                    documentPickerLauncher.launch(arrayOf("*/*"))
                },
                modifier = Modifier.weight(1f),
            )
            AttachmentActionTile(
                icon = Icons.Rounded.PhotoCamera,
                label = "拍照",
                containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                iconTint = MaterialTheme.colorScheme.primary,
                onClick = {
                    val granted = ContextCompat.checkSelfPermission(
                        context,
                        Manifest.permission.CAMERA,
                    ) == PackageManager.PERMISSION_GRANTED
                    if (granted) {
                        val uri = createTempCameraUri(context)
                        pendingCameraUri = uri
                        takePictureLauncher.launch(uri)
                    } else {
                        cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
                    }
                },
                modifier = Modifier.weight(1f),
            )
        }

        Spacer(modifier = Modifier.height(10.dp))

        // 相册标题栏
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = if (photos.isNotEmpty()) "相册照片（${photos.size}）" else "相册照片",
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.weight(1f),
            )
            if (galleryGranted) {
                TextButton(
                    onClick = {
                        systemPhotoPickerLauncher.launch(
                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                        )
                    },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                ) {
                    Text("系统相册", style = MaterialTheme.typography.labelMedium)
                }
            }
        }

        when {
            !galleryGranted -> {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Surface(
                            shape = CircleShape,
                            color = MaterialTheme.colorScheme.primaryContainer,
                            modifier = Modifier.size(38.dp),
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Icon(
                                    imageVector = Icons.Rounded.PhotoLibrary,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onPrimaryContainer,
                                    modifier = Modifier.size(19.dp),
                                )
                            }
                        }
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "授权访问相册",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                text = "授权后可在此直接点选并上滑浏览全部照片",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    Spacer(modifier = Modifier.height(10.dp))
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        FilledTonalButton(
                            onClick = { galleryPermissionLauncher.launch(galleryPermissionsToRequest()) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("授权相册")
                        }
                        OutlinedButton(
                            onClick = {
                                systemPhotoPickerLauncher.launch(
                                    PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                                )
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("系统相册选取")
                        }
                    }
                }
            }

            loadingPhotos && photos.isEmpty() -> {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                    contentAlignment = Alignment.Center,
                ) {
                    CircularProgressIndicator(modifier = Modifier.size(24.dp), strokeWidth = 2.5.dp)
                }
            }

            photos.isEmpty() -> {
                FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                    Text(
                        text = "暂未发现本地照片",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            else -> {
                LazyVerticalGrid(
                    columns = GridCells.Fixed(4),
                    state = gridState,
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f)
                        .nestedScroll(gridNestedScroll),
                    contentPadding = PaddingValues(bottom = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    items(photos, key = { it.id }) { photo ->
                        val selectedIndex = selectedUriOrder.indexOf(photo.uri)
                        GalleryPhotoTile(
                            photo = photo,
                            selectedNumber = if (selectedIndex >= 0) selectedIndex + 1 else null,
                            onToggle = {
                                onToggleAttachment(
                                    ComposerAttachment(
                                        uri = photo.uri,
                                        displayName = photo.displayName,
                                        mimeType = photo.mimeType,
                                        sizeBytes = photo.sizeBytes,
                                        isImage = true,
                                    ),
                                )
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun AttachmentActionTile(
    icon: ImageVector,
    label: String,
    containerColor: Color,
    iconTint: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    badge: String? = null,
) {
    Surface(
        shape = RoundedCornerShape(18.dp),
        color = containerColor,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.35f)),
        modifier = modifier
            .clip(RoundedCornerShape(18.dp))
            .clickable(onClick = onClick),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 11.dp, horizontal = 6.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surface.copy(alpha = 0.7f),
                    modifier = Modifier.size(36.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = icon,
                            contentDescription = label,
                            tint = iconTint,
                            modifier = Modifier.size(19.dp),
                        )
                    }
                }
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.Medium,
                    color = MaterialTheme.colorScheme.onSurface,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!badge.isNullOrBlank()) {
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .padding(end = 3.dp)
                        .size(18.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Text(
                            text = badge,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onPrimary,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun GalleryPhotoTile(
    photo: GalleryPhotoItem,
    selectedNumber: Int?,
    onToggle: () -> Unit,
) {
    val context = LocalContext.current
    val bitmap by produceState<ImageBitmap?>(initialValue = null, key1 = photo.uri) {
        value = loadAttachmentThumbnail(context, photo.uri, sizePx = 220)
    }

    val selected = selectedNumber != null
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        border = if (selected) {
            BorderStroke(2.dp, MaterialTheme.colorScheme.primary)
        } else {
            null
        },
        modifier = Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onToggle),
    ) {
        Box(modifier = Modifier.fillMaxSize()) {
            if (bitmap != null) {
                Image(
                    bitmap = bitmap!!,
                    contentDescription = photo.displayName,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            } else {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                )
            }

            if (selected) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.16f)),
                )
            }

            Surface(
                shape = CircleShape,
                color = if (selected) {
                    MaterialTheme.colorScheme.primary
                } else {
                    Color.Black.copy(alpha = 0.35f)
                },
                border = if (!selected) BorderStroke(1.2.dp, Color.White.copy(alpha = 0.85f)) else null,
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(5.dp)
                    .size(20.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    if (selectedNumber != null) {
                        Text(
                            text = "$selectedNumber",
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.Bold,
                            color = MaterialTheme.colorScheme.onPrimary,
                        )
                    }
                }
            }
        }
    }
}
