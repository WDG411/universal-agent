package com.agentreact.android.ui.theme

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

/**
 * [FlDataTable] 底部分页与状态重置栏（严格内嵌于表格卡片底部）。
 */
@Composable
internal fun FlDataTableFooter(
    totalCount: Int,
    safePageIndex: Int,
    totalPages: Int,
    hasActiveFilters: Boolean,
    hasCustomColumnWidths: Boolean,
    cardSurface: Color,
    strongDividerColor: Color,
    onResetFilters: () -> Unit,
    onResetColumnWidths: () -> Unit,
    onPageChange: (Int) -> Unit,
) {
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
                    onClick = onResetFilters,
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
            if (hasCustomColumnWidths) {
                TextButton(
                    onClick = onResetColumnWidths,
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
                    .clickable(enabled = canPrev) { onPageChange(safePageIndex - 1) },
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
                    .clickable(enabled = canNext) { onPageChange(safePageIndex + 1) },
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
