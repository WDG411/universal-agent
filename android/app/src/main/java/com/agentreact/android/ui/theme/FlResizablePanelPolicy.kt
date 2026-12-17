package com.agentreact.android.ui.theme

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp

/**
 * 纯 JVM 可测的高度边界与拖拽缩放策略：
 * - 按屏幕可用高度动态约束最大高度，杜绝小屏/横屏下「一页到底」撑爆页面；
 * - 统一处理拖拽增量限幅与双击/点按快捷展开还原。
 */
data class ResizableHeightBounds(
    val minDp: Float,
    val defaultDp: Float,
    val maxDp: Float,
)

object FlResizablePanelPolicy {
    private const val EXPANDED_SNAP_TOLERANCE_DP = 24f

    fun resolveBounds(
        minHeightDp: Float,
        defaultHeightDp: Float,
        maxHeightDp: Float,
        screenHeightDp: Float,
        maxScreenHeightFraction: Float = 0.62f,
    ): ResizableHeightBounds {
        val safeScreen = screenHeightDp.coerceAtLeast(320f)
        val safeFraction = maxScreenHeightFraction.coerceIn(0.25f, 0.85f)
        val screenCap = safeScreen * safeFraction
        val safeMin = minHeightDp.coerceAtLeast(64f)
        val effectiveMax = minOf(maxHeightDp, screenCap).coerceAtLeast(safeMin)
        val effectiveMin = safeMin.coerceAtMost(effectiveMax)
        val effectiveDefault = defaultHeightDp.coerceIn(effectiveMin, effectiveMax)
        return ResizableHeightBounds(
            minDp = effectiveMin,
            defaultDp = effectiveDefault,
            maxDp = effectiveMax,
        )
    }

    fun applyDragDelta(
        currentHeightDp: Float,
        dragDeltaDp: Float,
        bounds: ResizableHeightBounds,
    ): Float = (currentHeightDp + dragDeltaDp).coerceIn(bounds.minDp, bounds.maxDp)

    fun isNearMax(currentHeightDp: Float, bounds: ResizableHeightBounds): Boolean =
        bounds.maxDp - currentHeightDp <= EXPANDED_SNAP_TOLERANCE_DP

    fun toggleQuickHeight(currentHeightDp: Float, bounds: ResizableHeightBounds): Float =
        if (isNearMax(currentHeightDp, bounds)) bounds.defaultDp else bounds.maxDp
}

@Composable
internal fun FlResizeDragHandle(
    isDragging: Boolean,
    isExpanded: Boolean,
    canToggle: Boolean,
    onDragStart: () -> Unit,
    onDragDeltaPx: (Float) -> Unit,
    onDragEnd: () -> Unit,
    onQuickToggle: () -> Unit,
) {
    val latestOnDragStart by rememberUpdatedState(onDragStart)
    val latestOnDragDeltaPx by rememberUpdatedState(onDragDeltaPx)
    val latestOnDragEnd by rememberUpdatedState(onDragEnd)
    val latestOnQuickToggle by rememberUpdatedState(onQuickToggle)

    val pillWidth by animateDpAsState(
        targetValue = if (isDragging) 56.dp else 36.dp,
        animationSpec = tween(140),
        label = "resize_pill_w",
    )
    val pillColor by animateColorAsState(
        targetValue = if (isDragging) {
            MaterialTheme.colorScheme.primary
        } else {
            MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.36f)
        },
        animationSpec = tween(140),
        label = "resize_pill_c",
    )
    val barBg by animateColorAsState(
        targetValue = if (isDragging) {
            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.35f)
        } else {
            Color.Transparent
        },
        animationSpec = tween(140),
        label = "resize_bar_bg",
    )

    Column(modifier = Modifier.fillMaxWidth()) {
        HorizontalDivider(
            color = if (isDragging) {
                MaterialTheme.colorScheme.primary.copy(alpha = 0.35f)
            } else {
                MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.35f)
            },
        )
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(30.dp)
                .background(barBg)
                .pointerInput(Unit) {
                    detectVerticalDragGestures(
                        onDragStart = { latestOnDragStart() },
                        onDragEnd = { latestOnDragEnd() },
                        onDragCancel = { latestOnDragEnd() },
                        onVerticalDrag = { change, dragAmount ->
                            change.consume()
                            latestOnDragDeltaPx(dragAmount)
                        },
                    )
                }
                .pointerInput(canToggle) {
                    if (canToggle) {
                        detectTapGestures(
                            onDoubleTap = { latestOnQuickToggle() },
                        )
                    }
                }
                .padding(horizontal = 12.dp),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(
                    modifier = Modifier
                        .width(pillWidth)
                        .height(4.dp)
                        .clip(CircleShape)
                        .background(pillColor),
                )
                if (isDragging) {
                    Text(
                        text = "上下拖动缩放",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }

            if (canToggle && !isDragging) {
                Row(
                    modifier = Modifier
                        .align(Alignment.CenterEnd)
                        .clip(CircleShape)
                        .clickable(onClick = onQuickToggle)
                        .padding(horizontal = 6.dp, vertical = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.UnfoldMore,
                        contentDescription = if (isExpanded) "还原高度" else "拉大视口",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f),
                        modifier = Modifier.size(13.dp),
                    )
                    Text(
                        text = if (isExpanded) "还原" else "展开",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.78f),
                    )
                }
            }
        }
    }
}

internal fun Modifier.drawVerticalScrollIndicator(
    scrollState: ScrollState,
    thumbColor: Color,
): Modifier = drawWithContent {
    drawContent()
    if (scrollState.maxValue <= 0 || size.height <= 0f) return@drawWithContent
    val viewportH = size.height
    val totalH = viewportH + scrollState.maxValue.toFloat()
    val thumbW = 3.dp.toPx()
    val endPad = 3.dp.toPx()
    val minThumbH = 24.dp.toPx()
    val thumbH = (viewportH * (viewportH / totalH)).coerceIn(minThumbH, viewportH * 0.85f)
    val progress = (scrollState.value.toFloat() / scrollState.maxValue.toFloat()).coerceIn(0f, 1f)
    val thumbTop = (viewportH - thumbH) * progress
    drawRoundRect(
        color = thumbColor,
        topLeft = Offset(size.width - thumbW - endPad, thumbTop),
        size = Size(thumbW, thumbH),
        cornerRadius = CornerRadius(thumbW / 2f, thumbW / 2f),
    )
}

internal fun Modifier.drawLazyScrollIndicator(
    listState: LazyListState,
    thumbColor: Color,
): Modifier = drawWithContent {
    drawContent()
    val layout = listState.layoutInfo
    val totalItems = layout.totalItemsCount
    val visibleItems = layout.visibleItemsInfo
    if (
        totalItems <= 0 ||
        visibleItems.isEmpty() ||
        (!listState.canScrollForward && !listState.canScrollBackward) ||
        size.height <= 0f
    ) {
        return@drawWithContent
    }
    val viewportH = size.height
    val thumbW = 3.dp.toPx()
    val endPad = 3.dp.toPx()
    val minThumbH = 24.dp.toPx()
    val visibleFraction = (visibleItems.size.toFloat() / totalItems.toFloat()).coerceIn(0.12f, 0.88f)
    val thumbH = (viewportH * visibleFraction).coerceIn(minThumbH, viewportH * 0.85f)
    val maxFirstIndex = (totalItems - visibleItems.size).coerceAtLeast(1)
    val progress = (listState.firstVisibleItemIndex.toFloat() / maxFirstIndex.toFloat()).coerceIn(0f, 1f)
    val thumbTop = (viewportH - thumbH) * progress
    drawRoundRect(
        color = thumbColor,
        topLeft = Offset(size.width - thumbW - endPad, thumbTop),
        size = Size(thumbW, thumbH),
        cornerRadius = CornerRadius(thumbW / 2f, thumbW / 2f),
    )
}
