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

/**
 * 系统统一数据表格列定义。
 */
data class FlTableColumn<T>(
    val id: String,
    val header: String,
    val width: Dp,
    val alignment: Alignment = Alignment.CenterStart,
    val sortKey: ((T) -> Comparable<*>?)? = null,
    val cell: @Composable (T) -> Unit,
)

/**
 * 系统统一数据表格表头列筛选项定义。
 */
data class FlTableFilter<T>(
    val id: String,
    val label: String,
    val options: List<Pair<String, String>>,
    val valueOf: (T) -> String,
)

internal enum class FlSortDirection {
    NONE,
    ASC,
    DESC,
}

internal val FL_MIN_COLUMN_WIDTH = 64.dp
internal val FL_MAX_COLUMN_WIDTH = 420.dp

/**
 * 底部抽屉选择器统一搜索栏组件（CircleShape 胶囊样式）。
 */
@Composable
fun <T> FlDataTable(
    label: String,
    data: List<T>,
    columns: List<FlTableColumn<T>>,
    getRowId: (T) -> String,
    modifier: Modifier = Modifier,
    filters: List<FlTableFilter<T>> = emptyList(),
    searchText: ((T) -> String)? = null,
    searchPlaceholder: String = "搜索$label",
    action: (@Composable () -> Unit)? = null,
    defaultPageSize: Int = 10,
) {
    val density = LocalDensity.current
    val cardSurface = LocalSemanticColors.current.cardSurface
    val headerSurface = MaterialTheme.colorScheme.surfaceContainerLow
    val strongDividerColor = MaterialTheme.colorScheme.outlineVariant
    val subtleDividerColor = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f)

    var query by remember { mutableStateOf("") }
    var selectedFilters by remember { mutableStateOf<Map<String, Set<String>>>(emptyMap()) }
    var sortColumnId by remember { mutableStateOf<String?>(null) }
    var sortDirection by remember { mutableStateOf(FlSortDirection.NONE) }
    var pageIndex by remember { mutableIntStateOf(0) }
    val pageSize = defaultPageSize

    val customColumnWidths = remember { mutableStateMapOf<String, Dp>() }
    var resizingColumnId by remember { mutableStateOf<String?>(null) }

    fun widthOf(col: FlTableColumn<T>): Dp = customColumnWidths[col.id] ?: col.width

    // 将每个 FlTableFilter 精确绑定到对应的列表头单元格（禁止放到表格外部）
    val filtersByColumnId = remember(columns, filters) {
        val result = mutableMapOf<String, MutableList<FlTableFilter<T>>>()
        val columnIds = columns.map { it.id }.toSet()
        val firstColId = columns.firstOrNull()?.id
        filters.forEach { filter ->
            val targetColId = when {
                filter.id in columnIds -> filter.id
                filter.id == "status" && "enabled" in columnIds -> "enabled"
                else -> columns.firstOrNull { col ->
                    col.header.contains(filter.label) || filter.label.contains(col.header)
                }?.id ?: firstColId
            }
            if (targetColId != null) {
                result.getOrPut(targetColId) { mutableListOf() }.add(filter)
            }
        }
        result.mapValues { it.value.toList() }
    }

    val filteredAndSorted = remember(data, query, selectedFilters, sortColumnId, sortDirection, columns, filters) {
        val q = query.trim().lowercase()
        val filtered = data.filter { row ->
            val matchQuery = if (q.isEmpty() || searchText == null) {
                true
            } else {
                searchText(row).lowercase().contains(q)
            }
            if (!matchQuery) return@filter false
            filters.all { f ->
                val chosen = selectedFilters[f.id].orEmpty()
                chosen.isEmpty() || f.valueOf(row) in chosen
            }
        }

        val sortCol = columns.firstOrNull { it.id == sortColumnId }
        val keySelector = sortCol?.sortKey
        if (keySelector == null || sortDirection == FlSortDirection.NONE) {
            filtered
        } else {
            val comparator = Comparator<T> { a, b ->
                val va = keySelector(a)
                val vb = keySelector(b)
                val cmp = compareNullableComparables(va, vb)
                if (sortDirection == FlSortDirection.ASC) cmp else -cmp
            }
            filtered.sortedWith(comparator)
        }
    }

    val totalCount = filteredAndSorted.size
    val totalPages = ((totalCount + pageSize - 1) / pageSize).coerceAtLeast(1)

    LaunchedEffect(totalPages) {
        if (pageIndex >= totalPages) {
            pageIndex = (totalPages - 1).coerceAtLeast(0)
        }
    }

    val safePageIndex = pageIndex.coerceIn(0, totalPages - 1)
    val pageItems = remember(filteredAndSorted, safePageIndex, pageSize) {
        val from = (safePageIndex * pageSize).coerceAtMost(filteredAndSorted.size)
        val to = (from + pageSize).coerceAtMost(filteredAndSorted.size)
        filteredAndSorted.subList(from, to)
    }

    val hasActiveFilters = selectedFilters.values.any { it.isNotEmpty() }
    val horizontalScrollState = rememberScrollState()
    val stickyColumn = columns.firstOrNull()
    val scrollingColumns = if (columns.size > 1) columns.drop(1) else emptyList()

    fun toggleSort(col: FlTableColumn<T>) {
        if (col.sortKey == null) return
        if (sortColumnId != col.id) {
            sortColumnId = col.id
            sortDirection = FlSortDirection.ASC
        } else {
            sortDirection = when (sortDirection) {
                FlSortDirection.NONE -> FlSortDirection.ASC
                FlSortDirection.ASC -> FlSortDirection.DESC
                FlSortDirection.DESC -> FlSortDirection.NONE
            }
            if (sortDirection == FlSortDirection.NONE) sortColumnId = null
        }
        pageIndex = 0
    }

    fun toggleFilterOption(filterId: String, optionValue: String) {
        val current = selectedFilters[filterId].orEmpty()
        val next = if (optionValue in current) current - optionValue else current + optionValue
        selectedFilters = if (next.isEmpty()) {
            selectedFilters - filterId
        } else {
            selectedFilters + (filterId to next)
        }
        pageIndex = 0
    }

    fun clearFilter(filterId: String) {
        selectedFilters = selectedFilters - filterId
        pageIndex = 0
    }

    // 单一 20dp 圆角数据表格卡片（搜索栏 -> 表头内嵌筛选 -> 数据行 -> 内嵌分页栏）
    Surface(
        shape = FlCardShape,
        color = cardSurface,
        border = BorderStroke(1.dp, strongDividerColor),
        modifier = modifier.fillMaxSize(),
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            // 顶部嵌入搜索与操作条
            if (searchText != null || action != null) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (searchText != null) {
                        Surface(
                            shape = CircleShape,
                            color = MaterialTheme.colorScheme.surfaceContainerLow,
                            border = BorderStroke(1.dp, strongDividerColor),
                            modifier = Modifier
                                .weight(1f)
                                .height(36.dp),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .padding(horizontal = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Search,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(16.dp),
                                )
                                Box(
                                    modifier = Modifier.weight(1f),
                                    contentAlignment = Alignment.CenterStart,
                                ) {
                                    if (query.isEmpty()) {
                                        Text(
                                            text = searchPlaceholder,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f),
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                    BasicTextField(
                                        value = query,
                                        onValueChange = {
                                            query = it
                                            pageIndex = 0
                                        },
                                        singleLine = true,
                                        textStyle = MaterialTheme.typography.bodySmall.copy(
                                            color = MaterialTheme.colorScheme.onSurface,
                                        ),
                                        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                                        modifier = Modifier.fillMaxWidth(),
                                    )
                                }
                                if (query.isNotEmpty()) {
                                    IconButton(
                                        onClick = {
                                            query = ""
                                            pageIndex = 0
                                        },
                                        modifier = Modifier.size(20.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Rounded.Close,
                                            contentDescription = "清除搜索",
                                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier.size(14.dp),
                                        )
                                    }
                                }
                            }
                        }
                    } else {
                        Spacer(modifier = Modifier.weight(1f))
                    }
                    action?.invoke()
                }
                HorizontalDivider(color = strongDividerColor, thickness = 1.dp)
            }

            // 表头行：首列吸顶固定 + 右侧列横向滚动（每列直接内嵌 FilterAlt 筛选菜单）
            if (stickyColumn != null) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(IntrinsicSize.Min)
                        .background(headerSurface),
                ) {
                    DataTableHeaderCell(
                        col = stickyColumn,
                        width = widthOf(stickyColumn),
                        columnFilters = filtersByColumnId[stickyColumn.id].orEmpty(),
                        selectedFilters = selectedFilters,
                        isSorted = sortColumnId == stickyColumn.id && sortDirection != FlSortDirection.NONE,
                        sortDirection = sortDirection,
                        isResizing = resizingColumnId == stickyColumn.id,
                        showRightDivider = scrollingColumns.isNotEmpty(),
                        backgroundColor = headerSurface,
                        menuSurfaceColor = cardSurface,
                        verticalDividerColor = subtleDividerColor,
                        onClickSort = { toggleSort(stickyColumn) },
                        onToggleFilterOption = ::toggleFilterOption,
                        onClearFilter = ::clearFilter,
                        onStartResize = { resizingColumnId = stickyColumn.id },
                        onEndResize = { if (resizingColumnId == stickyColumn.id) resizingColumnId = null },
                        onResizeDelta = { deltaPx ->
                            val deltaDp = with(density) { deltaPx.toDp() }
                            val next = (widthOf(stickyColumn) + deltaDp)
                                .coerceIn(FL_MIN_COLUMN_WIDTH, FL_MAX_COLUMN_WIDTH)
                            customColumnWidths[stickyColumn.id] = next
                        },
                        onResetWidth = { customColumnWidths.remove(stickyColumn.id) },
                        modifier = Modifier.zIndex(2f),
                    )

                    if (scrollingColumns.isNotEmpty()) {
                        Row(
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight()
                                .horizontalScroll(horizontalScrollState),
                        ) {
                            scrollingColumns.forEachIndexed { idx, col ->
                                DataTableHeaderCell(
                                    col = col,
                                    width = widthOf(col),
                                    columnFilters = filtersByColumnId[col.id].orEmpty(),
                                    selectedFilters = selectedFilters,
                                    isSorted = sortColumnId == col.id && sortDirection != FlSortDirection.NONE,
                                    sortDirection = sortDirection,
                                    isResizing = resizingColumnId == col.id,
                                    showRightDivider = idx < scrollingColumns.lastIndex,
                                    backgroundColor = headerSurface,
                                    menuSurfaceColor = cardSurface,
                                    verticalDividerColor = subtleDividerColor,
                                    onClickSort = { toggleSort(col) },
                                    onToggleFilterOption = ::toggleFilterOption,
                                    onClearFilter = ::clearFilter,
                                    onStartResize = { resizingColumnId = col.id },
                                    onEndResize = { if (resizingColumnId == col.id) resizingColumnId = null },
                                    onResizeDelta = { deltaPx ->
                                        val deltaDp = with(density) { deltaPx.toDp() }
                                        val next = (widthOf(col) + deltaDp)
                                            .coerceIn(FL_MIN_COLUMN_WIDTH, FL_MAX_COLUMN_WIDTH)
                                        customColumnWidths[col.id] = next
                                    },
                                    onResetWidth = { customColumnWidths.remove(col.id) },
                                )
                            }
                        }
                    }
                }
                HorizontalDivider(color = strongDividerColor, thickness = 1.dp)
            }

            // 表体区
            if (pageItems.isEmpty() || stickyColumn == null) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                    contentAlignment = Alignment.Center,
                ) {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Inbox,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                            modifier = Modifier.size(32.dp),
                        )
                        Text(
                            text = if (query.isNotBlank() || hasActiveFilters) "暂无匹配的$label" else "暂无$label",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            } else {
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                ) {
                    itemsIndexed(
                        items = pageItems,
                        key = { _, item -> getRowId(item) },
                    ) { idx, row ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(IntrinsicSize.Min)
                                .background(cardSurface),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            // 首列吸顶固定（不透明底色完全遮挡下方滚动列）
                            Box(
                                modifier = Modifier
                                    .width(widthOf(stickyColumn))
                                    .fillMaxHeight()
                                    .zIndex(2f)
                                    .background(cardSurface)
                                    .clipToBounds(),
                            ) {
                                Box(
                                    modifier = Modifier
                                        .fillMaxSize()
                                        .padding(horizontal = 12.dp, vertical = 12.dp)
                                        .clipToBounds(),
                                    contentAlignment = stickyColumn.alignment,
                                ) {
                                    stickyColumn.cell(row)
                                }
                                if (scrollingColumns.isNotEmpty()) {
                                    val isResizing = resizingColumnId == stickyColumn.id
                                    Box(
                                        modifier = Modifier
                                            .align(Alignment.CenterEnd)
                                            .fillMaxHeight()
                                            .width(if (isResizing) 2.dp else 1.dp)
                                            .background(
                                                if (isResizing) MaterialTheme.colorScheme.primary else subtleDividerColor,
                                            ),
                                    )
                                }
                            }

                            // 非首列横向滚动（与表头共享同一个 horizontalScrollState）
                            if (scrollingColumns.isNotEmpty()) {
                                Row(
                                    modifier = Modifier
                                        .weight(1f)
                                        .fillMaxHeight()
                                        .horizontalScroll(horizontalScrollState),
                                ) {
                                    scrollingColumns.forEachIndexed { colIdx, col ->
                                        val isResizing = resizingColumnId == col.id
                                        Box(
                                            modifier = Modifier
                                                .width(widthOf(col))
                                                .fillMaxHeight()
                                                .clipToBounds(),
                                        ) {
                                            Box(
                                                modifier = Modifier
                                                    .fillMaxSize()
                                                    .padding(horizontal = 12.dp, vertical = 12.dp)
                                                    .clipToBounds(),
                                                contentAlignment = col.alignment,
                                            ) {
                                                col.cell(row)
                                            }
                                            if (colIdx < scrollingColumns.lastIndex) {
                                                Box(
                                                    modifier = Modifier
                                                        .align(Alignment.CenterEnd)
                                                        .fillMaxHeight()
                                                        .width(if (isResizing) 2.dp else 1.dp)
                                                        .background(
                                                            if (isResizing) {
                                                                MaterialTheme.colorScheme.primary
                                                            } else {
                                                                subtleDividerColor
                                                            },
                                                        ),
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if (idx < pageItems.lastIndex) {
                            HorizontalDivider(color = subtleDividerColor, thickness = 1.dp)
                        }
                    }
                }
            }

            // 底部分页栏（严格内嵌于 20dp 表格卡片底部，对齐 Stitch table-interactive）
            HorizontalDivider(color = strongDividerColor, thickness = 1.dp)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(cardSurface)
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "共 $totalCount 条",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    if (hasActiveFilters) {
                        TextButton(
                            onClick = {
                                selectedFilters = emptyMap()
                                pageIndex = 0
                            },
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                            modifier = Modifier.height(26.dp),
                        ) {
                            Text(
                                text = "重置筛选",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.primary,
                            )
                        }
                    }
                    if (customColumnWidths.isNotEmpty()) {
                        TextButton(
                            onClick = { customColumnWidths.clear() },
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                            modifier = Modifier.height(26.dp),
                        ) {
                            Text(
                                text = "重置列宽",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val canPrev = safePageIndex > 0
                    val canNext = safePageIndex + 1 < totalPages
                    Surface(
                        shape = RoundedCornerShape(8.dp),
                        color = Color.Transparent,
                        border = BorderStroke(
                            1.dp,
                            strongDividerColor.copy(alpha = if (canPrev) 1f else 0.4f),
                        ),
                        modifier = Modifier
                            .size(28.dp)
                            .clip(RoundedCornerShape(8.dp))
                            .clickable(enabled = canPrev) { pageIndex = safePageIndex - 1 },
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.Rounded.ChevronLeft,
                                contentDescription = "上一页",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(
                                    alpha = if (canPrev) 1f else 0.4f,
                                ),
                                modifier = Modifier.size(16.dp),
                            )
                        }
                    }
                    Text(
                        text = "${safePageIndex + 1} / $totalPages",
                        style = AppMonoTypography.monoSmall,
                        color = MaterialTheme.colorScheme.onSurface,
                        modifier = Modifier.padding(horizontal = 8.dp),
                    )
                    Surface(
                        shape = RoundedCornerShape(8.dp),
                        color = Color.Transparent,
                        border = BorderStroke(
                            1.dp,
                            strongDividerColor.copy(alpha = if (canNext) 1f else 0.4f),
                        ),
                        modifier = Modifier
                            .size(28.dp)
                            .clip(RoundedCornerShape(8.dp))
                            .clickable(enabled = canNext) { pageIndex = safePageIndex + 1 },
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.Rounded.ChevronRight,
                                contentDescription = "下一页",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(
                                    alpha = if (canNext) 1f else 0.4f,
                                ),
                                modifier = Modifier.size(16.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

