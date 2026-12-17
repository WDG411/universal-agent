package com.agentreact.android.ui.theme

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import kotlin.math.abs

/**
 * 系统级可缩放滚动视口（Column 内容版）：
 * - 严格限制最大高度并在内部垂直滚动，自带右侧细滚动条与底边渐隐提示；
 * - 底部提供独立触控手柄，支持上下拖拽无级缩放高度，双击或点按右侧按钮可一键在默认高度与最大高度间切换；
 * - 拖拽手势与边界滚动均做了父容器防抢占处理，安全嵌套于 `ModalBottomSheet`、`verticalScroll` 或 `LazyColumn` 内。
 */
@Composable
fun FlResizableScrollBox(
    modifier: Modifier = Modifier,
    minHeight: Dp = 120.dp,
    defaultHeight: Dp = 240.dp,
    maxHeight: Dp = 460.dp,
    maxScreenHeightFraction: Float = 0.60f,
    showFrame: Boolean = true,
    shape: Shape = FlInnerShape,
    containerColor: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    contentPadding: PaddingValues = PaddingValues(10.dp),
    verticalArrangement: Arrangement.Vertical = Arrangement.spacedBy(8.dp),
    lockParentScrollOnEdge: Boolean = true,
    scrollState: ScrollState = rememberScrollState(),
    content: @Composable ColumnScope.() -> Unit,
) {
    val canScroll = scrollState.maxValue > 0
    val thumbColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.32f)

    FlResizableBoxShell(
        modifier = modifier,
        minHeight = minHeight,
        defaultHeight = defaultHeight,
        maxHeight = maxHeight,
        maxScreenHeightFraction = maxScreenHeightFraction,
        showFrame = showFrame,
        shape = shape,
        containerColor = containerColor,
        canScrollForward = scrollState.canScrollForward,
        canScrollAny = canScroll,
        lockParentScrollOnEdge = lockParentScrollOnEdge,
    ) { viewportModifier ->
        Column(
            modifier = viewportModifier
                .drawVerticalScrollIndicator(scrollState = scrollState, thumbColor = thumbColor)
                .verticalScroll(scrollState)
                .padding(contentPadding),
            verticalArrangement = verticalArrangement,
            content = content,
        )
    }
}

/**
 * 系统级可缩放虚拟列表视口（LazyColumn 内容版）：
 * - 适用于代打记录、通讯录、诊断事件流、音色/模型列表等任意条目数量的数据集合；
 * - 强制施加有限 `maxHeight` 约束，可安全嵌套在外部 `verticalScroll` / `ModalBottomSheet` 中零崩溃，
 *   并支持底部手柄上下拖拽缩放高度与一键展开/还原。
 */
@Composable
fun FlResizableLazyBox(
    modifier: Modifier = Modifier,
    minHeight: Dp = 140.dp,
    defaultHeight: Dp = 250.dp,
    maxHeight: Dp = 480.dp,
    maxScreenHeightFraction: Float = 0.60f,
    showFrame: Boolean = true,
    shape: Shape = FlInnerShape,
    containerColor: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    contentPadding: PaddingValues = PaddingValues(10.dp),
    verticalArrangement: Arrangement.Vertical = Arrangement.spacedBy(8.dp),
    lockParentScrollOnEdge: Boolean = true,
    listState: LazyListState = rememberLazyListState(),
    content: LazyListScope.() -> Unit,
) {
    val canScroll = listState.canScrollBackward || listState.canScrollForward
    val thumbColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.32f)

    FlResizableBoxShell(
        modifier = modifier,
        minHeight = minHeight,
        defaultHeight = defaultHeight,
        maxHeight = maxHeight,
        maxScreenHeightFraction = maxScreenHeightFraction,
        showFrame = showFrame,
        shape = shape,
        containerColor = containerColor,
        canScrollForward = listState.canScrollForward,
        canScrollAny = canScroll,
        lockParentScrollOnEdge = lockParentScrollOnEdge,
    ) { viewportModifier ->
        LazyColumn(
            state = listState,
            modifier = viewportModifier
                .drawLazyScrollIndicator(listState = listState, thumbColor = thumbColor),
            contentPadding = contentPadding,
            verticalArrangement = verticalArrangement,
            content = content,
        )
    }
}

/**
 * 系统级带标题栏的可折叠 + 可上下拉缩放列表卡片（替代各类“展开后一页到底”的长区块）。
 */
@Composable
fun FlResizableSectionCard(
    title: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    badgeText: String? = null,
    subtitle: String? = null,
    collapsible: Boolean = true,
    expanded: Boolean = true,
    onExpandedChange: ((Boolean) -> Unit)? = null,
    minHeight: Dp = 140.dp,
    defaultHeight: Dp = 256.dp,
    maxHeight: Dp = 480.dp,
    maxScreenHeightFraction: Float = 0.60f,
    containerColor: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    contentPadding: PaddingValues = PaddingValues(start = 10.dp, end = 10.dp, top = 6.dp, bottom = 10.dp),
    verticalArrangement: Arrangement.Vertical = Arrangement.spacedBy(6.dp),
    trailingHeader: (@Composable () -> Unit)? = null,
    content: LazyListScope.() -> Unit,
) {
    Surface(
        shape = FlInnerShape,
        color = containerColor,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(FlInnerShape)
                    .then(
                        if (collapsible && onExpandedChange != null) {
                            Modifier.clickable { onExpandedChange(!expanded) }
                        } else {
                            Modifier
                        },
                    )
                    .padding(horizontal = 12.dp, vertical = 10.dp),
            ) {
                if (icon != null) {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(modifier = Modifier.width(8.dp))
                }
                Column(modifier = Modifier.weight(1f)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (!badgeText.isNullOrBlank()) {
                            FlTagPill(text = badgeText)
                        }
                    }
                    if (!subtitle.isNullOrBlank()) {
                        Text(
                            text = subtitle,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                if (trailingHeader != null) {
                    trailingHeader()
                }
                if (collapsible) {
                    Icon(
                        imageVector = if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                        contentDescription = if (expanded) "收起" else "展开",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }

            AnimatedVisibility(visible = !collapsible || expanded) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    HorizontalDivider(
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.42f),
                    )
                    FlResizableLazyBox(
                        minHeight = minHeight,
                        defaultHeight = defaultHeight,
                        maxHeight = maxHeight,
                        maxScreenHeightFraction = maxScreenHeightFraction,
                        showFrame = false,
                        containerColor = containerColor,
                        contentPadding = contentPadding,
                        verticalArrangement = verticalArrangement,
                        content = content,
                    )
                }
            }
        }
    }
}

@Composable
private fun FlResizableBoxShell(
    modifier: Modifier,
    minHeight: Dp,
    defaultHeight: Dp,
    maxHeight: Dp,
    maxScreenHeightFraction: Float,
    showFrame: Boolean,
    shape: Shape,
    containerColor: Color,
    canScrollForward: Boolean,
    canScrollAny: Boolean,
    lockParentScrollOnEdge: Boolean,
    viewportContent: @Composable (viewportModifier: Modifier) -> Unit,
) {
    val configuration = LocalConfiguration.current
    val density = LocalDensity.current
    val haptic = LocalHapticFeedback.current

    val bounds = remember(
        minHeight,
        defaultHeight,
        maxHeight,
        configuration.screenHeightDp,
        maxScreenHeightFraction,
    ) {
        FlResizablePanelPolicy.resolveBounds(
            minHeightDp = minHeight.value,
            defaultHeightDp = defaultHeight.value,
            maxHeightDp = maxHeight.value,
            screenHeightDp = configuration.screenHeightDp.toFloat(),
            maxScreenHeightFraction = maxScreenHeightFraction,
        )
    }

    var targetHeightDp by remember(bounds.defaultDp) { mutableFloatStateOf(bounds.defaultDp) }
    var measuredViewportHeightDp by remember { mutableFloatStateOf(0f) }
    var isDragging by remember { mutableStateOf(false) }
    var hitBoundHapticGuard by remember { mutableStateOf(false) }

    val clampedTargetDp = targetHeightDp.coerceIn(bounds.minDp, bounds.maxDp)
    val animatedHeight by animateDpAsState(
        targetValue = clampedTargetDp.dp,
        animationSpec = tween(durationMillis = if (isDragging) 0 else AppMotion.StateChangeMs + 60),
        label = "fl_resizable_height",
    )
    val displayedMaxHeight = if (isDragging) clampedTargetDp.dp else animatedHeight
    val isExpanded = FlResizablePanelPolicy.isNearMax(clampedTargetDp, bounds)

    val edgeLockConnection = remember(lockParentScrollOnEdge, canScrollAny) {
        object : NestedScrollConnection {
            override fun onPostScroll(
                consumed: Offset,
                available: Offset,
                source: NestedScrollSource,
            ): Offset = if (lockParentScrollOnEdge && canScrollAny && available.y != 0f) {
                Offset(0f, available.y)
            } else {
                Offset.Zero
            }

            override suspend fun onPostFling(
                consumed: Velocity,
                available: Velocity,
            ): Velocity = if (lockParentScrollOnEdge && canScrollAny && available.y != 0f) {
                Velocity(0f, available.y)
            } else {
                Velocity.Zero
            }
        }
    }

    val innerBody: @Composable () -> Unit = {
        Column(modifier = Modifier.fillMaxWidth()) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = displayedMaxHeight)
                    .onSizeChanged { size ->
                        measuredViewportHeightDp = size.height / density.density
                    }
                    .nestedScroll(edgeLockConnection),
            ) {
                viewportContent(Modifier.fillMaxWidth())

                if (canScrollForward) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.BottomCenter)
                            .fillMaxWidth()
                            .height(20.dp)
                            .background(
                                Brush.verticalGradient(
                                    colors = listOf(
                                        Color.Transparent,
                                        containerColor.copy(alpha = 0.92f),
                                    ),
                                ),
                            ),
                    )
                }
            }

            val showHandle = canScrollAny ||
                isDragging ||
                measuredViewportHeightDp >= bounds.minDp ||
                abs(clampedTargetDp - bounds.defaultDp) > 4f
            if (showHandle) {
                FlResizeDragHandle(
                    isDragging = isDragging,
                    isExpanded = isExpanded,
                    canToggle = bounds.maxDp - bounds.minDp > 36f,
                    onDragStart = {
                        isDragging = true
                        hitBoundHapticGuard = false
                        if (measuredViewportHeightDp > 0f && measuredViewportHeightDp < clampedTargetDp) {
                            targetHeightDp = measuredViewportHeightDp.coerceIn(bounds.minDp, bounds.maxDp)
                        }
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    },
                    onDragDeltaPx = { deltaPx ->
                        val deltaDp = deltaPx / density.density
                        val next = FlResizablePanelPolicy.applyDragDelta(
                            currentHeightDp = targetHeightDp,
                            dragDeltaDp = deltaDp,
                            bounds = bounds,
                        )
                        val atEdge = next <= bounds.minDp + 0.5f || next >= bounds.maxDp - 0.5f
                        if (atEdge && !hitBoundHapticGuard) {
                            hitBoundHapticGuard = true
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        } else if (!atEdge) {
                            hitBoundHapticGuard = false
                        }
                        targetHeightDp = next
                    },
                    onDragEnd = {
                        isDragging = false
                        hitBoundHapticGuard = false
                    },
                    onQuickToggle = {
                        targetHeightDp = FlResizablePanelPolicy.toggleQuickHeight(clampedTargetDp, bounds)
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    },
                )
            }
        }
    }

    if (showFrame) {
        Surface(
            shape = shape,
            color = containerColor,
            border = BorderStroke(
                width = if (isDragging) 1.2.dp else 0.8.dp,
                color = if (isDragging) {
                    MaterialTheme.colorScheme.primary.copy(alpha = 0.55f)
                } else {
                    MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)
                },
            ),
            modifier = modifier.fillMaxWidth(),
        ) {
            innerBody()
        }
    } else {
        Box(modifier = modifier.fillMaxWidth()) {
            innerBody()
        }
    }
}
