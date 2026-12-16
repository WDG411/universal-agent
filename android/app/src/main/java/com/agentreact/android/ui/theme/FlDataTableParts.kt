package com.agentreact.android.ui.theme

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.FilterAlt
import androidx.compose.material.icons.rounded.Inbox
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex

@Composable
fun FlSheetSearchBar(
    query: String,
    onQueryChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        modifier = modifier
            .fillMaxWidth()
            .height(40.dp),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Search,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(18.dp),
            )
            Box(
                modifier = Modifier.weight(1f),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (query.isEmpty()) {
                    Text(
                        text = placeholder,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                BasicTextField(
                    value = query,
                    onValueChange = onQueryChange,
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(
                        color = MaterialTheme.colorScheme.onSurface,
                    ),
                    cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (query.isNotEmpty()) {
                IconButton(
                    onClick = { onQueryChange("") },
                    modifier = Modifier.size(24.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "清除搜索",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
    }
}

/**
 * 通用可拖拽列宽数据表格组件（1:1 对齐 Stitch table-interactive 规格书）：
 * - 单一 20dp 圆角外容器（cardSurface + 1dp outlineVariant 描边），内嵌 36dp 胶囊搜索框与底部分页栏
 * - 筛选入口严格内嵌在对应列表头单元格右侧（FilterAlt 漏斗按钮 + 表头下拉筛选菜单），表格上方无额外筛选栏
 * - 表头（surfaceContainerLow）与所有数据行贯通 1dp 纵向列分割线（outlineVariant 50%）
 * - 首列吸顶固定（不透明底色 + zIndex 置于滚动列之上），其余列横向滚动
 * - 每列表头右缘 12dp 横向拖拽热区，拖拽时高亮 2dp primary 竖线，双击重置单列宽
 * - 所有单元格严格 Modifier.clipToBounds()，拖窄绝不溢出或重叠
 */
@Composable
internal fun <T> DataTableHeaderCell(
    col: FlTableColumn<T>,
    width: Dp,
    columnFilters: List<FlTableFilter<T>>,
    selectedFilters: Map<String, Set<String>>,
    isSorted: Boolean,
    sortDirection: FlSortDirection,
    isResizing: Boolean,
    showRightDivider: Boolean,
    backgroundColor: Color,
    menuSurfaceColor: Color,
    verticalDividerColor: Color,
    onClickSort: () -> Unit,
    onToggleFilterOption: (filterId: String, optionValue: String) -> Unit,
    onClearFilter: (filterId: String) -> Unit,
    onStartResize: () -> Unit,
    onEndResize: () -> Unit,
    onResizeDelta: (Float) -> Unit,
    onResetWidth: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val sortable = col.sortKey != null
    val hasActiveColFilter = columnFilters.any { f -> selectedFilters[f.id].orEmpty().isNotEmpty() }
    var filterMenuExpanded by remember { mutableStateOf(false) }

    val horizontalArrangement = when (col.alignment) {
        Alignment.Center, Alignment.TopCenter, Alignment.BottomCenter -> Arrangement.Center
        Alignment.CenterEnd, Alignment.TopEnd, Alignment.BottomEnd -> Arrangement.End
        else -> Arrangement.Start
    }

    Box(
        modifier = modifier
            .width(width)
            .fillMaxHeight()
            .background(backgroundColor)
            .clipToBounds(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(start = 12.dp, end = 12.dp, top = 8.dp, bottom = 8.dp)
                .clipToBounds(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = horizontalArrangement,
        ) {
            // 列标题 + 排序箭头
            Row(
                modifier = Modifier
                    .weight(1f, fill = false)
                    .clip(RoundedCornerShape(6.dp))
                    .then(if (sortable) Modifier.clickable(onClick = onClickSort) else Modifier)
                    .padding(vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = col.header,
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.Medium,
                    color = if (isSorted || hasActiveColFilter) {
                        MaterialTheme.colorScheme.onSurface
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (sortable) {
                    Icon(
                        imageVector = when {
                            !isSorted -> Icons.Rounded.UnfoldMore
                            sortDirection == FlSortDirection.ASC -> Icons.Rounded.ArrowUpward
                            else -> Icons.Rounded.ArrowDownward
                        },
                        contentDescription = "排序",
                        tint = if (isSorted) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.55f)
                        },
                        modifier = Modifier.size(14.dp),
                    )
                }
            }

            // 表头内嵌列筛选漏斗按钮 + 下拉菜单（完全对齐 Stitch filter_alt 设计）
            if (columnFilters.isNotEmpty()) {
                Spacer(modifier = Modifier.width(2.dp))
                Box {
                    Box(
                        modifier = Modifier
                            .size(24.dp)
                            .clip(RoundedCornerShape(6.dp))
                            .background(
                                if (hasActiveColFilter) {
                                    MaterialTheme.colorScheme.primary.copy(alpha = 0.12f)
                                } else {
                                    Color.Transparent
                                },
                            )
                            .clickable { filterMenuExpanded = true },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.FilterAlt,
                            contentDescription = "筛选${col.header}",
                            tint = if (hasActiveColFilter) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                            modifier = Modifier.size(15.dp),
                        )
                    }

                    DropdownMenu(
                        expanded = filterMenuExpanded,
                        onDismissRequest = { filterMenuExpanded = false },
                        shape = RoundedCornerShape(14.dp),
                        containerColor = menuSurfaceColor,
                        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                        modifier = Modifier.widthIn(min = 132.dp, max = 210.dp),
                    ) {
                        columnFilters.forEachIndexed { fIdx, filter ->
                            if (fIdx > 0) {
                                HorizontalDivider(
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                                    modifier = Modifier.padding(vertical = 4.dp),
                                )
                            }
                            if (columnFilters.size > 1) {
                                Text(
                                    text = filter.label,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                                )
                            }
                            val chosen = selectedFilters[filter.id].orEmpty()
                            val allSelected = chosen.isEmpty()

                            DropdownMenuItem(
                                text = {
                                    Text(
                                        text = "全部${if (columnFilters.size == 1) "" else filter.label}",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = if (allSelected) {
                                            MaterialTheme.colorScheme.onSurface
                                        } else {
                                            MaterialTheme.colorScheme.onSurfaceVariant
                                        },
                                        fontWeight = if (allSelected) FontWeight.SemiBold else FontWeight.Normal,
                                    )
                                },
                                trailingIcon = if (allSelected) {
                                    {
                                        Icon(
                                            imageVector = Icons.Rounded.Check,
                                            contentDescription = null,
                                            tint = MaterialTheme.colorScheme.primary,
                                            modifier = Modifier.size(16.dp),
                                        )
                                    }
                                } else null,
                                onClick = {
                                    onClearFilter(filter.id)
                                    filterMenuExpanded = false
                                },
                                modifier = Modifier
                                    .padding(horizontal = 6.dp, vertical = 1.dp)
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(
                                        if (allSelected) {
                                            MaterialTheme.colorScheme.secondaryContainer
                                        } else {
                                            Color.Transparent
                                        },
                                    ),
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                            )

                            filter.options.forEach { (value, optionLabel) ->
                                val isSelected = value in chosen
                                DropdownMenuItem(
                                    text = {
                                        Text(
                                            text = optionLabel,
                                            style = MaterialTheme.typography.labelMedium,
                                            color = if (isSelected) {
                                                MaterialTheme.colorScheme.onSurface
                                            } else {
                                                MaterialTheme.colorScheme.onSurfaceVariant
                                            },
                                            fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    },
                                    trailingIcon = if (isSelected) {
                                        {
                                            Icon(
                                                imageVector = Icons.Rounded.Check,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.primary,
                                                modifier = Modifier.size(16.dp),
                                            )
                                        }
                                    } else null,
                                    onClick = {
                                        onToggleFilterOption(filter.id, value)
                                    },
                                    modifier = Modifier
                                        .padding(horizontal = 6.dp, vertical = 1.dp)
                                        .clip(RoundedCornerShape(8.dp))
                                        .background(
                                            if (isSelected) {
                                                MaterialTheme.colorScheme.secondaryContainer
                                            } else {
                                                Color.Transparent
                                            },
                                        ),
                                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                                )
                            }
                        }
                    }
                }
            }
        }

        // 右缘 12dp 透明横向拖拽热区 + 贯通纵向分割线（拖拽时高亮为 2dp primary 竖线）
        Box(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .fillMaxHeight()
                .width(12.dp)
                .pointerInput(col.id) {
                    detectTapGestures(onDoubleTap = { onResetWidth() })
                }
                .pointerInput(col.id) {
                    detectHorizontalDragGestures(
                        onDragStart = { onStartResize() },
                        onDragEnd = { onEndResize() },
                        onDragCancel = { onEndResize() },
                        onHorizontalDrag = { change, dragAmount ->
                            change.consume()
                            onResizeDelta(dragAmount)
                        },
                    )
                },
            contentAlignment = Alignment.CenterEnd,
        ) {
            if (showRightDivider || isResizing) {
                Box(
                    modifier = Modifier
                        .fillMaxHeight()
                        .width(if (isResizing) 2.dp else 1.dp)
                        .background(
                            if (isResizing) MaterialTheme.colorScheme.primary else verticalDividerColor,
                        ),
                )
            }
        }
    }
}

@Suppress("UNCHECKED_CAST")
internal fun compareNullableComparables(a: Comparable<*>?, b: Comparable<*>?): Int {
    if (a == null && b == null) return 0
    if (a == null) return 1
    if (b == null) return -1
    return runCatching { (a as Comparable<Any>).compareTo(b) }
        .getOrElse { a.toString().compareTo(b.toString(), ignoreCase = true) }
}
