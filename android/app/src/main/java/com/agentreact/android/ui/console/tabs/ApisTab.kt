package com.agentreact.android.ui.console.tabs

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ManagedApiItem
import com.agentreact.android.ui.console.ConsoleStatusPill
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter

@Composable
fun ApisTab(
    apis: List<ManagedApiItem>,
    canWrite: Boolean,
    loading: Boolean,
    busy: Boolean,
    onToggleApi: (String, Boolean) -> Unit,
) {
    if (loading && apis.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
        return
    }

    val methodOptions = remember(apis) {
        apis.map { it.method.uppercase() }.distinct().sorted().map { it to it }
    }
    val apiFilters = remember(methodOptions) {
        buildList {
            if (methodOptions.isNotEmpty()) {
                add(FlTableFilter<ManagedApiItem>("method", "方法", methodOptions) { it.method.uppercase() })
            }
            add(
                FlTableFilter<ManagedApiItem>(
                    id = "status",
                    label = "状态",
                    options = listOf("enabled" to "已启用", "disabled" to "已停用"),
                    valueOf = { if (it.enabled) "enabled" else "disabled" },
                ),
            )
        }
    }
    val apiColumns = remember(canWrite, busy) {
        listOf<FlTableColumn<ManagedApiItem>>(
            FlTableColumn("path", "接口路径", 200.dp, sortKey = { it.path }) { api ->
                Column {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Surface(
                            shape = RoundedCornerShape(6.dp),
                            color = MaterialTheme.colorScheme.secondaryContainer,
                        ) {
                            Text(
                                text = api.method.uppercase(),
                                style = MaterialTheme.typography.labelSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = MaterialTheme.colorScheme.onSecondaryContainer,
                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                            )
                        }
                        Text(
                            text = api.path,
                            style = MaterialTheme.typography.bodySmall,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (api.name.isNotBlank()) {
                        Text(
                            text = api.name,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            },
            FlTableColumn("desc", "说明", 160.dp) { api ->
                Text(
                    text = api.description.ifBlank { "-" },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            FlTableColumn("enabled", "启用", 84.dp, sortKey = { it.enabled }) { api ->
                if (canWrite) {
                    Switch(
                        checked = api.enabled,
                        enabled = !busy,
                        onCheckedChange = { checked -> onToggleApi(api.key, checked) },
                    )
                } else {
                    ConsoleStatusPill(label = if (api.enabled) "已启用" else "已停用", active = api.enabled)
                }
            },
        )
    }

    FlDataTable(
        label = "接口",
        data = apis,
        columns = apiColumns,
        filters = apiFilters,
        getRowId = { it.key },
        searchText = { "${it.method} ${it.path} ${it.name} ${it.description}" },
        modifier = Modifier.fillMaxSize(),
    )
}
