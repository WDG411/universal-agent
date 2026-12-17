package com.agentreact.android.ui.chat

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PhoneForwarded
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.audio.LocalPstnPlayback
import com.agentreact.android.core.network.ThreadMessageItem
import com.agentreact.android.ui.theme.FlInnerShape
import com.agentreact.android.ui.voice.PstnRecordingMiniPlayer

/**
 * 代打电话起呼单与归档摘要系统卡片（居中通栏，不按聊天气泡渲染；归档卡片自动挂载通话录音迷你播放器与时间轴回放入口）。
 */
@Composable
internal fun PstnCallEventCard(
    message: ThreadMessageItem,
    isArchive: Boolean,
    threadId: String? = null,
) {
    val playbackController = LocalPstnPlayback.current
    val callsByThread = playbackController?.callsByThread?.collectAsState()?.value.orEmpty()
    val linkedCall = if (isArchive && !threadId.isNullOrBlank()) callsByThread[threadId] else null

    LaunchedEffect(isArchive, threadId, playbackController) {
        if (isArchive && !threadId.isNullOrBlank() && playbackController != null) {
            playbackController.ensureCallForThread(threadId)
        }
    }
    val bodyLines = remember(message.content) {
        message.content
            .lineSequence()
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .dropWhile {
                it.startsWith(PstnTranscriptClassifier.KICKOFF_PREFIX) ||
                    it.startsWith(PstnTranscriptClassifier.ARCHIVE_PREFIX)
            }
            .map { it.removePrefix("- ").trim() }
            .toList()
    }

    Surface(
        shape = FlInnerShape,
        color = if (isArchive) {
            MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.42f)
        } else {
            MaterialTheme.colorScheme.surfaceContainerLow
        },
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    imageVector = if (isArchive) Icons.Rounded.CallEnd else Icons.Rounded.PhoneForwarded,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = if (isArchive) "通话归档" else "发起代打电话",
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
            if (bodyLines.isEmpty()) {
                Text(
                    text = message.content.trim(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                bodyLines.forEach { line ->
                    Text(
                        text = line,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (isArchive && linkedCall != null) {
                Spacer(modifier = Modifier.height(4.dp))
                PstnRecordingMiniPlayer(call = linkedCall)
            }
        }
    }
}

/**
 * 代打电话记录中的「对方发言」气泡（左侧呈现，避免误以用户视角显示在右侧）。
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun PstnRemoteMessageBubble(
    message: ThreadMessageItem,
    remoteLabel: String,
) {
    val clipboard = LocalClipboardManager.current
    var menuOpen by remember(message.id) { mutableStateOf(false) }
    val bubbleShape = RoundedCornerShape(topStart = 8.dp, topEnd = 20.dp, bottomStart = 20.dp, bottomEnd = 20.dp)

    Column(
        modifier = Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.Start,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            modifier = Modifier.padding(start = 2.dp, bottom = 4.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(20.dp)
                    .clip(CircleShape)
                    .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Person,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(13.dp),
                )
            }
            Text(
                text = remoteLabel.ifBlank { "对方" },
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Box {
            Surface(
                shape = bubbleShape,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)),
                modifier = Modifier
                    .widthIn(max = 310.dp)
                    .clip(bubbleShape)
                    .combinedClickable(
                        onClick = {},
                        onLongClick = { menuOpen = true },
                    ),
            ) {
                Text(
                    text = message.content,
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.padding(horizontal = 15.dp, vertical = 11.dp),
                )
            }
            DropdownMenu(
                expanded = menuOpen,
                onDismissRequest = { menuOpen = false },
                shape = RoundedCornerShape(16.dp),
            ) {
                DropdownMenuItem(
                    text = { Text("复制") },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Rounded.ContentCopy,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                    },
                    onClick = {
                        menuOpen = false
                        clipboard.setText(AnnotatedString(message.content))
                    },
                )
            }
        }
    }
}

/**
 * 代打电话记录中的「我（分身）发言」气泡（右侧呈现，代表用户本人立场）。
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun PstnSelfCloneMessageBubble(
    message: ThreadMessageItem,
) {
    val clipboard = LocalClipboardManager.current
    var menuOpen by remember(message.id) { mutableStateOf(false) }
    val bubbleShape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp, bottomStart = 20.dp, bottomEnd = 8.dp)

    Column(
        modifier = Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.End,
    ) {
        Text(
            text = "我（分身）",
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.Medium,
            color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.padding(end = 4.dp, bottom = 4.dp),
        )
        Box {
            Surface(
                shape = bubbleShape,
                color = MaterialTheme.colorScheme.primaryContainer,
                border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.22f)),
                modifier = Modifier
                    .widthIn(max = 310.dp)
                    .clip(bubbleShape)
                    .combinedClickable(
                        onClick = {},
                        onLongClick = { menuOpen = true },
                    ),
            ) {
                Text(
                    text = message.content,
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                    modifier = Modifier.padding(horizontal = 15.dp, vertical = 11.dp),
                )
            }
            DropdownMenu(
                expanded = menuOpen,
                onDismissRequest = { menuOpen = false },
                shape = RoundedCornerShape(16.dp),
            ) {
                DropdownMenuItem(
                    text = { Text("复制") },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Rounded.ContentCopy,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                    },
                    onClick = {
                        menuOpen = false
                        clipboard.setText(AnnotatedString(message.content))
                    },
                )
            }
        }
        Spacer(modifier = Modifier.height(1.dp))
    }
}
