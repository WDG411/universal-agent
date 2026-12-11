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
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * 系统统一数据表格列定义（对齐网页端 DataTable.tsx）。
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
 * 系统统一数据表格多选筛选项定义（对齐网页端 TableColumnFilter）。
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
private val FL_MIN_COLUMN_WIDTH = 56.dp
private val FL_MAX_COLUMN_WIDTH = 420.dp

/**
 * 底部抽屉选择器统一搜索栏组件：
 * 用于模型选择、音色选择、表格多选筛选等 ModalBottomSheet 顶部快速过滤。
 */
@Composable
fun FlSheetSearchBar(
    query: String,
    onQueryChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
        modifier = modifier
            .fillMaxWidth()
            .height(42.dp),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 12.dp),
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
 * 系统统一数据表格组件：
 * 内置顶部搜索、多选列筛选（带搜索 BottomSheet）、列头点击三态排序、
 * 表头右侧拖拽调节列宽（双击重置单列）、横向滚动粘性表头与底部分页栏。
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
    var query by remember { mutableStateOf("") }
    var selectedFilters by remember { mutableStateOf<Map<String, Set<String>>>(emptyMap()) }
    var activeFilterSheet by remember { mutableStateOf<FlTableFilter<T>?>(null) }
    var sortColumnId by remember { mutableStateOf<String?>(null) }
    var sortDirection by remember { mutableStateOf(FlSortDirection.NONE) }
    var pageIndex by remember { mutableIntStateOf(0) }
    var pageSize by remember { mutableIntStateOf(defaultPageSize) }
    var pageSizeMenuOpen by remember { mutableStateOf(false) }

    // 用户手动拖拽调节后的列宽覆盖表（按列 ID 持久化在当前表格生命周期内）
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
    val totalTableWidth = columns.fold(0.dp) { acc, col -> acc + widthOf(col) } + 16.dp

    Column(
        modifier = modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // 1. 顶部搜索与操作栏
        if (searchText != null || action != null) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (searchText != null) {
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
                        modifier = Modifier
                            .weight(1f)
                            .height(42.dp),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(horizontal = 12.dp),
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
                                        text = searchPlaceholder,
                                        style = MaterialTheme.typography.bodyMedium,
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
                                    textStyle = MaterialTheme.typography.bodyMedium.copy(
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
                } else {
                    Spacer(modifier = Modifier.weight(1f))
                }
                action?.invoke()
            }
        }

        // 2. 多选筛选条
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

        // 3. 横向滚动 + 粘性表头（支持列宽拖拽调节）数据区
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surface,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f)),
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .horizontalScroll(horizontalScrollState),
            ) {
                Column(modifier = Modifier.width(totalTableWidth)) {
                    // 粘性表头
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.72f))
                            .padding(horizontal = 8.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        columns.forEach { col ->
                            val colWidth = widthOf(col)
                            val isSorted = sortColumnId == col.id && sortDirection != FlSortDirection.NONE
                            val isResizing = resizingColumnId == col.id
                            val sortable = col.sortKey != null
                            Box(
                                modifier = Modifier.width(colWidth),
                                contentAlignment = Alignment.Center,
                            ) {
                                Box(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(end = 10.dp)
                                        .clip(RoundedCornerShape(8.dp))
                                        .then(
                                            if (sortable) {
                                                Modifier.clickable {
                                                    if (sortColumnId != col.id) {
                                                        sortColumnId = col.id
                                                        sortDirection = FlSortDirection.ASC
                                                    } else {
                                                        sortDirection = when (sortDirection) {
                                                            FlSortDirection.NONE -> FlSortDirection.ASC
                                                            FlSortDirection.ASC -> FlSortDirection.DESC
                                                            FlSortDirection.DESC -> FlSortDirection.NONE
                                                        }
                                                    }
                                                    pageIndex = 0
                                                }
                                            } else {
                                                Modifier
                                            },
                                        )
                                        .padding(horizontal = 6.dp, vertical = 4.dp),
                                    contentAlignment = col.alignment,
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                                    ) {
                                        Text(
                                            text = col.header,
                                            style = MaterialTheme.typography.labelMedium,
                                            fontWeight = FontWeight.SemiBold,
                                            color = if (isSorted || isResizing) {
                                                MaterialTheme.colorScheme.primary
                                            } else {
                                                MaterialTheme.colorScheme.onSurfaceVariant
                                            },
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (sortable) {
                                            val sortIcon = when {
                                                !isSorted -> Icons.Rounded.UnfoldMore
                                                sortDirection == FlSortDirection.ASC -> Icons.Rounded.ArrowUpward
                                                else -> Icons.Rounded.ArrowDownward
                                            }
                                            Icon(
                                                imageVector = sortIcon,
                                                contentDescription = "排序",
                                                tint = if (isSorted) {
                                                    MaterialTheme.colorScheme.primary
                                                } else {
                                                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.65f)
                                                },
                                                modifier = Modifier.size(14.dp),
                                            )
                                        }
                                    }
                                }

                                // 列宽拖拽手柄（横向拖动调宽，双击恢复默认列宽）
                                Box(
                                    modifier = Modifier
                                        .align(Alignment.CenterEnd)
                                        .width(14.dp)
                                        .height(26.dp)
                                        .pointerInput(col.id) {
                                            detectTapGestures(
                                                onDoubleTap = { customColumnWidths.remove(col.id) },
                                            )
                                        }
                                        .pointerInput(col.id, col.width) {
                                            detectHorizontalDragGestures(
                                                onDragStart = { resizingColumnId = col.id },
                                                onDragEnd = { resizingColumnId = null },
                                                onDragCancel = { resizingColumnId = null },
                                                onHorizontalDrag = { change, dragAmount ->
                                                    change.consume()
                                                    val deltaDp = with(density) { dragAmount.toDp() }
                                                    val current = customColumnWidths[col.id] ?: col.width
                                                    val next = (current + deltaDp).coerceIn(FL_MIN_COLUMN_WIDTH, FL_MAX_COLUMN_WIDTH)
                                                    customColumnWidths[col.id] = next
                                                },
                                            )
                                        },
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Box(
                                        modifier = Modifier
                                            .width(if (isResizing) 3.dp else 2.dp)
                                            .height(if (isResizing) 20.dp else 14.dp)
                                            .clip(RoundedCornerShape(2.dp))
                                            .background(
                                                if (isResizing) {
                                                    MaterialTheme.colorScheme.primary
                                                } else {
                                                    MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.7f)
                                                },
                                            ),
                                    )
                                }
                            }
                        }
                    }

                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))

                    if (pageItems.isEmpty()) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .weight(1f),
                            contentAlignment = Alignment.Center,
                        ) {
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                                modifier = Modifier.padding(24.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Inbox,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                                    modifier = Modifier.size(28.dp),
                                )
                                Text(
                                    text = if (query.isNotBlank() || hasActiveFilters) "没有匹配的$label" else "暂无$label",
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
                                        .background(
                                            if (idx % 2 == 1) {
                                                MaterialTheme.colorScheme.surfaceContainerLowest
                                            } else {
                                                MaterialTheme.colorScheme.surface
                                            },
                                        )
                                        .padding(horizontal = 8.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    columns.forEach { col ->
                                        Box(
                                            modifier = Modifier
                                                .width(widthOf(col))
                                                .padding(horizontal = 6.dp),
                                            contentAlignment = col.alignment,
                                        ) {
                                            col.cell(row)
                                        }
                                    }
                                }
                                HorizontalDivider(
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.28f),
                                )
                            }
                        }
                    }
                }
            }
        }

        // 4. 底部分页栏
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = 6.dp),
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
                Box {
                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
                        modifier = Modifier
                            .clip(RoundedCornerShape(10.dp))
                            .clickable { pageSizeMenuOpen = true },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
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
                                text = { Text("${size} 条/页") },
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
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.Medium,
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

    // 多选筛选抽屉（内置搜索框）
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
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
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
                        fontWeight = FontWeight.SemiBold,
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
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(
                                    text = optionLabel,
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurface,
                                )
                            }
                        }
                    }
                }
                Spacer(modifier = Modifier.height(16.dp))
            }
        }
    }
}

@Suppress("UNCHECKED_CAST")
private fun compareNullableComparables(a: Comparable<*>?, b: Comparable<*>?): Int {
    if (a == null && b == null) return 0
    if (a == null) return 1
    if (b == null) return -1
    return runCatching { (a as Comparable<Any>).compareTo(b) }.getOrElse {
        a.toString().compareTo(b.toString(), ignoreCase = true)
    }
}
