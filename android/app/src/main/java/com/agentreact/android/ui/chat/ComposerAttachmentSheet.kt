package com.agentreact.android.ui.chat

import android.Manifest
import android.content.pm.PackageManager
import android.net.Uri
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
import com.agentreact.android.core.media.ComposerAttachment
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.media.GalleryPhotoItem
import com.agentreact.android.ui.theme.FlTonalCard

/**
 * 紧贴输入框下方的内联扩展托盘（不遮挡输入框）：
 * - 顶部四宫格：知识库 / 打电话 / 文件 / 拍照
 * - 下方 4 列相册照片：点击即实时同步到上方输入框预览条，无需额外点「添加」；选完可直接点输入框打字或发送
 * - 向上滑动手势或上滑相册区域平滑展开至近全屏浏览全部照片，下滑自动收起
 * - 非 UI 媒体查询、权限判断与缩略图缓存均委托给 [DeviceMediaRepository]。
 */
@Composable
fun ComposerAttachmentTray(
    mediaRepository: DeviceMediaRepository,
    knowledgeEnabled: Boolean = true,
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

    var galleryGranted by remember { mutableStateOf(mediaRepository.hasGalleryReadPermission()) }
    var photos by remember { mutableStateOf<List<GalleryPhotoItem>>(emptyList()) }
    var loadingPhotos by remember { mutableStateOf(false) }
    var pendingCameraUri by remember { mutableStateOf<Uri?>(null) }
    val gridState = rememberLazyGridState()

    val galleryPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestMultiplePermissions(),
    ) { _ ->
        galleryGranted = mediaRepository.hasGalleryReadPermission()
    }

    val takePictureLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.TakePicture(),
    ) { success ->
        val captured = pendingCameraUri
        pendingCameraUri = null
        if (success && captured != null) {
            onAddAttachments(listOf(mediaRepository.resolveUriAttachment(captured, forceImage = true)))
        }
    }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            val uri = mediaRepository.createTempCameraUri()
            pendingCameraUri = uri
            takePictureLauncher.launch(uri)
        }
    }

    val documentPickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isNotEmpty()) {
            onAddAttachments(uris.map { mediaRepository.resolveUriAttachment(it, forceImage = false) })
        }
    }

    val systemPhotoPickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickMultipleVisualMedia(maxItems = 9),
    ) { uris ->
        if (uris.isNotEmpty()) {
            onAddAttachments(uris.map { mediaRepository.resolveUriAttachment(it, forceImage = true) })
        }
    }

    LaunchedEffect(galleryGranted) {
        if (galleryGranted) {
            loadingPhotos = true
            photos = mediaRepository.queryDevicePhotos()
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

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (knowledgeEnabled) {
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
            }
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
                        val uri = mediaRepository.createTempCameraUri()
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
                            onClick = {
                                galleryPermissionLauncher.launch(mediaRepository.galleryPermissionsToRequest())
                            },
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
                            mediaRepository = mediaRepository,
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
    mediaRepository: DeviceMediaRepository,
    photo: GalleryPhotoItem,
    selectedNumber: Int?,
    onToggle: () -> Unit,
) {
    val bitmap by produceState<ImageBitmap?>(initialValue = null, key1 = photo.uri) {
        value = mediaRepository.loadThumbnail(photo.uri, sizePx = 220)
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
            val resolvedBitmap = bitmap
            if (resolvedBitmap != null) {
                Image(
                    bitmap = resolvedBitmap,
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
