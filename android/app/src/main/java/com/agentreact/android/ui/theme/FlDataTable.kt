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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.FilterList
import androidx.compose.material.icons.rounded.Inbox
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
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
 * 系统统一数据表格多选筛选项定义。
 */
data class FlTableFilter<T>(
    val id: String,
    val label: String,
    val options: List<Pair<String, String>>,
    val valueOf: (T) -> String,
)

private enum class FlSortDirection {
    NONE,
    ASC,
    DESC,
}

private val FL_PAGE_SIZES = listOf(10, 20, 50)
private val FL_MIN_COLUMN_WIDTH = 64.dp
private val FL_MAX_COLUMN_WIDTH = 420.dp

/**
 * 底部抽屉选择器统一搜索栏组件（CircleShape 胶囊样式）。
 */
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
 * 通用可拖拽列宽数据表格组件（1:1 对齐 Universal Agent 规格书）：
 * - 20dp 圆角外容器（cardSurface + 1dp outlineVariant 描边），内嵌 36dp 胶囊搜索框
 * - 表头（surfaceContainerLow）与所有数据行贯通完整 1dp 纵向列分割线
 * - 首列吸顶固定（不透明底色 + zIndex 置于滚动列之上），其余列横向滚动
 * - 每列表头右缘 12dp 横向拖拽热区，拖拽时高亮 2dp primary 竖线，双击重置单列宽
 * - 所有单元格严格 Modifier.clipToBounds()，拖窄绝不溢出或重叠
 */
@OptIn(ExperimentalMaterial3Api::class)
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
    val dividerColor = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f)
    val verticalDividerColor = MaterialTheme.colorScheme.outlineVariant

    var query by remember { mutableStateOf("") }
    var selectedFilters by remember { mutableStateOf<Map<String, Set<String>>>(emptyMap()) }
    var activeFilterSheet by remember { mutableStateOf<FlTableFilter<T>?>(null) }
    var sortColumnId by remember { mutableStateOf<String?>(null) }
    var sortDirection by remember { mutableStateOf(FlSortDirection.NONE) }
    var pageIndex by remember { mutableIntStateOf(0) }
    var pageSize by remember { mutableIntStateOf(defaultPageSize) }
    var pageSizeMenuOpen by remember { mutableStateOf(false) }

    val customColumnWidths = remember { mutableStateMapOf<String, Dp>() }
    var resizingColumnId by remember { mutableStateOf<String?>(null) }

    fun widthOf(col: FlTableColumn<T>): Dp = customColumnWidths[col.id] ?: col.width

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

    Column(
        modifier = modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // 多选筛选条（有筛选器时显示在卡片上方）
        if (filters.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                filters.forEach { f ->
                    val chosen = selectedFilters[f.id].orEmpty()
                    val count = chosen.size
                    FilterChip(
                        selected = count > 0,
                        onClick = { activeFilterSheet = f },
                        shape = CircleShape,
                        leadingIcon = {
                            Icon(
                                imageVector = Icons.Rounded.FilterList,
                                contentDescription = null,
                                modifier = Modifier.size(16.dp),
                            )
                        },
                        label = {
                            Text(
                                text = if (count > 0) "${f.label} ($count)" else f.label,
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 1,
                            )
                        },
                    )
                }
                if (hasActiveFilters) {
                    TextButton(
                        onClick = {
                            selectedFilters = emptyMap()
                            pageIndex = 0
                        },
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                    ) {
                        Text("重置筛选", style = MaterialTheme.typography.labelMedium)
                    }
                }
            }
        }

        // 20dp 圆角数据表格卡片（内嵌 36dp 胶囊搜索框 + 首列吸顶 + 全贯通 1dp 纵向列分割线）
        Surface(
            shape = FlCardShape,
            color = cardSurface,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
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
                                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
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
                    HorizontalDivider(color = dividerColor, thickness = 1.dp)
                }

                // 表头行：首列吸顶固定 + 右侧列横向滚动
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
                            isSorted = sortColumnId == stickyColumn.id && sortDirection != FlSortDirection.NONE,
                            sortDirection = sortDirection,
                            isResizing = resizingColumnId == stickyColumn.id,
                            showRightDivider = scrollingColumns.isNotEmpty(),
                            backgroundColor = headerSurface,
                            verticalDividerColor = verticalDividerColor,
                            onClickSort = { toggleSort(stickyColumn) },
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
                                        isSorted = sortColumnId == col.id && sortDirection != FlSortDirection.NONE,
                                        sortDirection = sortDirection,
                                        isResizing = resizingColumnId == col.id,
                                        showRightDivider = idx < scrollingColumns.lastIndex,
                                        backgroundColor = headerSurface,
                                        verticalDividerColor = verticalDividerColor,
                                        onClickSort = { toggleSort(col) },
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
                    HorizontalDivider(color = dividerColor, thickness = 1.dp)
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
                        ) { _, row ->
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
                                            .padding(horizontal = 10.dp, vertical = 10.dp)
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
                                                    if (isResizing) MaterialTheme.colorScheme.primary else verticalDividerColor,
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
                                        scrollingColumns.forEachIndexed { idx, col ->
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
                                                        .padding(horizontal = 10.dp, vertical = 10.dp)
                                                        .clipToBounds(),
                                                    contentAlignment = col.alignment,
                                                ) {
                                                    col.cell(row)
                                                }
                                                if (idx < scrollingColumns.lastIndex) {
                                                    Box(
                                                        modifier = Modifier
                                                            .align(Alignment.CenterEnd)
                                                            .fillMaxHeight()
                                                            .width(if (isResizing) 2.dp else 1.dp)
                                                            .background(
                                                                if (isResizing) {
                                                                    MaterialTheme.colorScheme.primary
                                                                } else {
                                                                    verticalDividerColor
                                                                },
                                                            ),
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            HorizontalDivider(color = dividerColor, thickness = 1.dp)
                        }
                    }
                }
            }
        }

        // 底部分页栏
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = "共 $totalCount 条",
                    style = AppMonoTypography.monoSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Box {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                        modifier = Modifier
                            .clip(CircleShape)
                            .clickable { pageSizeMenuOpen = true },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = "${pageSize}条/页",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurface,
                            )
                            Icon(
                                imageVector = Icons.Rounded.UnfoldMore,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(14.dp),
                            )
                        }
                    }
                    DropdownMenu(
                        expanded = pageSizeMenuOpen,
                        onDismissRequest = { pageSizeMenuOpen = false },
                    ) {
                        FL_PAGE_SIZES.forEach { size ->
                            DropdownMenuItem(
                                text = { Text("$size 条/页") },
                                onClick = {
                                    pageSize = size
                                    pageIndex = 0
                                    pageSizeMenuOpen = false
                                },
                            )
                        }
                    }
                }
                if (customColumnWidths.isNotEmpty()) {
                    TextButton(
                        onClick = { customColumnWidths.clear() },
                        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                    ) {
                        Text("重置列宽", style = MaterialTheme.typography.labelSmall)
                    }
                }
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                IconButton(
                    onClick = { if (safePageIndex > 0) pageIndex = safePageIndex - 1 },
                    enabled = safePageIndex > 0,
                    modifier = Modifier.size(32.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ChevronLeft,
                        contentDescription = "上一页",
                        modifier = Modifier.size(20.dp),
                    )
                }
                Text(
                    text = "${safePageIndex + 1} / $totalPages",
                    style = AppMonoTypography.monoSmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                IconButton(
                    onClick = { if (safePageIndex + 1 < totalPages) pageIndex = safePageIndex + 1 },
                    enabled = safePageIndex + 1 < totalPages,
                    modifier = Modifier.size(32.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ChevronRight,
                        contentDescription = "下一页",
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }
    }

    // 多选筛选抽屉
    activeFilterSheet?.let { filter ->
        val chosen = selectedFilters[filter.id].orEmpty()
        var filterQuery by remember(filter.id) { mutableStateOf("") }
        val visibleOptions = remember(filter.options, filterQuery) {
            val q = filterQuery.trim().lowercase()
            if (q.isEmpty()) filter.options else filter.options.filter { (v, lbl) ->
                lbl.lowercase().contains(q) || v.lowercase().contains(q)
            }
        }
        ModalBottomSheet(
            onDismissRequest = { activeFilterSheet = null },
            containerColor = cardSurface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 20.dp, vertical = 8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = "筛选：${filter.label}",
                        style = MaterialTheme.typography.titleMedium,
                    )
                    if (chosen.isNotEmpty()) {
                        TextButton(
                            onClick = {
                                selectedFilters = selectedFilters - filter.id
                                pageIndex = 0
                            },
                        ) {
                            Text("清空")
                        }
                    }
                }
                Spacer(modifier = Modifier.height(8.dp))
                FlSheetSearchBar(
                    query = filterQuery,
                    onQueryChange = { filterQuery = it },
                    placeholder = "搜索${filter.label}",
                )
                Spacer(modifier = Modifier.height(8.dp))
                if (visibleOptions.isEmpty()) {
                    Text(
                        text = "未找到匹配项",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(vertical = 16.dp),
                    )
                } else {
                    LazyColumn(
                        modifier = Modifier.heightIn(max = 340.dp),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        itemsIndexed(visibleOptions, key = { _, opt -> opt.first }) { _, (value, optionLabel) ->
                            val checked = value in chosen
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(12.dp))
                                    .clickable {
                                        val next = if (checked) chosen - value else chosen + value
                                        selectedFilters = if (next.isEmpty()) {
                                            selectedFilters - filter.id
                                        } else {
                                            selectedFilters + (filter.id to next)
                                        }
                                        pageIndex = 0
                                    }
                                    .padding(horizontal = 6.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Checkbox(
                                    checked = checked,
                                    onCheckedChange = {
                                        val next = if (checked) chosen - value else chosen + value
                                        selectedFilters = if (next.isEmpty()) {
                                            selectedFilters - filter.id
                                        } else {
                                            selectedFilters + (filter.id to next)
                                        }
                                        pageIndex = 0
                                    },
                                )
                                Text(
                                    text = optionLabel,
                                    style = MaterialTheme.typography.bodyMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }
                Spacer(modifier = Modifier.height(12.dp))
            }
        }
    }
}

@Composable
private fun <T> DataTableHeaderCell(
    col: FlTableColumn<T>,
    width: Dp,
    isSorted: Boolean,
    sortDirection: FlSortDirection,
    isResizing: Boolean,
    showRightDivider: Boolean,
    backgroundColor: Color,
    verticalDividerColor: Color,
    onClickSort: () -> Unit,
    onStartResize: () -> Unit,
    onEndResize: () -> Unit,
    onResizeDelta: (Float) -> Unit,
    onResetWidth: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val sortable = col.sortKey != null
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
                .padding(start = 10.dp, end = 12.dp, top = 10.dp, bottom = 10.dp)
                .clip(RoundedCornerShape(6.dp))
                .then(if (sortable) Modifier.clickable(onClick = onClickSort) else Modifier)
                .clipToBounds(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                text = col.header,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color = if (isSorted) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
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
                        MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f)
                    },
                    modifier = Modifier.size(14.dp),
                )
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
private fun compareNullableComparables(a: Comparable<*>?, b: Comparable<*>?): Int {
    if (a == null && b == null) return 0
    if (a == null) return 1
    if (b == null) return -1
    return runCatching { (a as Comparable<Any>).compareTo(b) }
        .getOrElse { a.toString().compareTo(b.toString(), ignoreCase = true) }
}
