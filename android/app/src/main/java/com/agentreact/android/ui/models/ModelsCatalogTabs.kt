package com.agentreact.android.ui.models

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.CloudSync
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.NetworkCheck
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import com.agentreact.android.core.network.ModelConsoleResponse
import com.agentreact.android.core.network.ModelViewItem
import com.agentreact.android.core.network.PlatformViewItem
import com.agentreact.android.core.network.RoleViewItem
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter

@Composable
internal fun RolesTabSection(
    roles: List<RoleViewItem>,
    modelMap: Map<String, ModelViewItem>,
    canManage: Boolean,
    busy: Boolean,
    onEditRole: (RoleViewItem) -> Unit,
) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item {
            FlSectionHeader(
                title = "全局默认职责模型",
                subtitle = if (canManage) "点击任意职责切换默认模型" else "当前账号仅支持只读查看",
            )
        }
        items(roles, key = { it.role }) { role ->
            val displayLabel = modelMap[role.modelId]?.displayName ?: role.modelId.ifBlank { "未配置" }
            ModelRoleSelectorCard(
                label = role.label,
                kindLabel = modelKindLabel(role.kind),
                currentModelLabel = displayLabel,
                enabled = canManage && !busy,
                actionText = if (canManage) "切换" else null,
                onClick = { onEditRole(role) },
            )
        }
    }
}

@Composable
internal fun ModelsTabSection(
    data: ModelConsoleResponse,
    platformMap: Map<String, PlatformViewItem>,
    canManage: Boolean,
    busy: Boolean,
    onToggleEnabled: (ModelViewItem, Boolean) -> Unit,
    onCreateModel: () -> Unit,
    onEditModel: (ModelViewItem) -> Unit,
    onDeleteModel: (ModelViewItem) -> Unit,
) {
    val kindOptions = remember(data.models) {
        data.models.map { it.kind }.distinct().map { it to modelKindLabel(it) }
    }
    val platformOptions = remember(data.platforms) {
        data.platforms.map { it.id to it.name }
    }
    val modelFilters = remember(kindOptions, platformOptions) {
        buildList {
            if (kindOptions.isNotEmpty()) {
                add(FlTableFilter<ModelViewItem>("kind", "类型", kindOptions) { it.kind })
            }
            if (platformOptions.isNotEmpty()) {
                add(FlTableFilter<ModelViewItem>("platform", "平台", platformOptions) { it.platformId })
            }
            add(
                FlTableFilter<ModelViewItem>(
                    "status",
                    "状态",
                    listOf("enabled" to "已启用", "disabled" to "已停用"),
                ) { if (it.enabled) "enabled" else "disabled" },
            )
        }
    }
    val modelColumns = remember(platformMap, canManage, busy) {
        buildList<FlTableColumn<ModelViewItem>> {
            add(
                FlTableColumn("name", "模型名称", 185.dp, sortKey = { it.displayName.lowercase() }) { model ->
                    Column {
                        Text(
                            text = model.displayName,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = model.upstreamName,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                },
            )
            add(
                FlTableColumn("kind", "类型", 84.dp, sortKey = { it.kind }) { model ->
                    Surface(shape = RoundedCornerShape(6.dp), color = MaterialTheme.colorScheme.secondaryContainer) {
                        Text(
                            text = modelKindLabel(model.kind),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSecondaryContainer,
                            maxLines = 1,
                            modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp),
                        )
                    }
                },
            )
            add(
                FlTableColumn(
                    "platform",
                    "所属平台",
                    120.dp,
                    sortKey = { platformMap[it.platformId]?.name.orEmpty().lowercase() },
                ) { model ->
                    Text(
                        text = platformMap[model.platformId]?.name ?: "未知平台",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurface,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
            )
            add(
                FlTableColumn("quota", "剩余额度", 136.dp, sortKey = { it.quotaRemaining ?: Long.MAX_VALUE }) { model ->
                    val quotaText = formatQuota(model.quotaRemaining, model.quotaTotal, model.quotaUnit, model.quotaExhausted)
                    if (quotaText != null) {
                        Surface(
                            shape = RoundedCornerShape(6.dp),
                            color = if (model.quotaExhausted) {
                                MaterialTheme.colorScheme.errorContainer
                            } else {
                                MaterialTheme.colorScheme.tertiaryContainer
                            },
                        ) {
                            Text(
                                text = quotaText,
                                style = MaterialTheme.typography.labelSmall,
                                color = if (model.quotaExhausted) {
                                    MaterialTheme.colorScheme.onErrorContainer
                                } else {
                                    MaterialTheme.colorScheme.onTertiaryContainer
                                },
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp),
                            )
                        }
                    } else {
                        Text("—", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                },
            )
            add(
                FlTableColumn("status", "启用", 76.dp, alignment = Alignment.Center, sortKey = { if (it.enabled) 0 else 1 }) { model ->
                    Switch(
                        checked = model.enabled,
                        enabled = canManage && !busy,
                        onCheckedChange = { checked -> onToggleEnabled(model, checked) },
                    )
                },
            )
            if (canManage) {
                add(
                    FlTableColumn("actions", "操作", 96.dp, alignment = Alignment.CenterEnd) { model ->
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            IconButton(
                                onClick = { onEditModel(model) },
                                enabled = !busy,
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(Icons.Rounded.Edit, contentDescription = "编辑", modifier = Modifier.size(18.dp))
                            }
                            IconButton(
                                onClick = { onDeleteModel(model) },
                                enabled = !busy,
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(
                                    Icons.Rounded.Delete,
                                    contentDescription = "删除",
                                    tint = MaterialTheme.colorScheme.error,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    },
                )
            }
        }
    }

    FlDataTable(
        label = "模型",
        data = data.models,
        columns = modelColumns,
        getRowId = { it.id },
        filters = modelFilters,
        searchText = { m ->
            "${m.displayName} ${m.upstreamName} ${platformMap[m.platformId]?.name.orEmpty()} ${modelKindLabel(m.kind)}"
        },
        searchPlaceholder = "搜索模型名称、标识或平台",
        action = if (canManage) {
            {
                FilledTonalButton(
                    onClick = onCreateModel,
                    enabled = !busy,
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                    modifier = Modifier.height(42.dp),
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(17.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("新增", style = MaterialTheme.typography.labelLarge)
                }
            }
        } else null,
    )
}

@Composable
internal fun PlatformsTabSection(
    data: ModelConsoleResponse,
    canManage: Boolean,
    busy: Boolean,
    onImportBailian: (String) -> Unit,
    onTestPlatform: (PlatformViewItem) -> Unit,
    onCreatePlatform: () -> Unit,
    onEditPlatform: (PlatformViewItem) -> Unit,
    onDeletePlatform: (PlatformViewItem) -> Unit,
) {
    val providerOptions = remember(data.platforms, data.providers) {
        data.platforms.map { it.provider }.distinct().map { p ->
            p to (data.providers.firstOrNull { it.name == p }?.label ?: p)
        }
    }
    val platformFilters = remember(providerOptions) {
        if (providerOptions.size > 1) {
            listOf(FlTableFilter<PlatformViewItem>("provider", "服务商", providerOptions) { it.provider })
        } else emptyList()
    }
    val modelCountByPlatform = remember(data.models) {
        data.models.groupingBy { it.platformId }.eachCount()
    }
    val platformColumns = remember(data.providers, modelCountByPlatform, canManage, busy) {
        buildList<FlTableColumn<PlatformViewItem>> {
            add(
                FlTableColumn("name", "平台名称", 150.dp, sortKey = { it.name.lowercase() }) { platform ->
                    Column {
                        Text(
                            text = platform.name,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = if (platform.hasApiKey) "已配置密钥" else "未配置密钥",
                            style = MaterialTheme.typography.labelSmall,
                            color = if (platform.hasApiKey) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                },
            )
            add(
                FlTableColumn("provider", "服务商", 110.dp, sortKey = { it.provider }) { platform ->
                    val providerLabel = data.providers.firstOrNull { it.name == platform.provider }?.label ?: platform.provider
                    Surface(shape = RoundedCornerShape(6.dp), color = MaterialTheme.colorScheme.secondaryContainer) {
                        Text(
                            text = providerLabel,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSecondaryContainer,
                            maxLines = 1,
                            modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp),
                        )
                    }
                },
            )
            add(
                FlTableColumn("count", "模型数", 76.dp, alignment = Alignment.Center, sortKey = { modelCountByPlatform[it.id] ?: 0 }) { platform ->
                    Text("${modelCountByPlatform[platform.id] ?: 0}", style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.Medium)
                },
            )
            add(
                FlTableColumn("baseUrl", "接口地址", 200.dp, sortKey = { it.baseUrl.orEmpty() }) { platform ->
                    Text(
                        text = platform.baseUrl?.takeIf { it.isNotBlank() } ?: "默认地址",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
            )
            if (canManage) {
                add(
                    FlTableColumn("actions", "操作", 164.dp, alignment = Alignment.CenterEnd) { platform ->
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            IconButton(
                                enabled = !busy,
                                modifier = Modifier.size(34.dp),
                                onClick = { onTestPlatform(platform) },
                            ) {
                                Icon(
                                    Icons.Rounded.NetworkCheck,
                                    contentDescription = "测试连接",
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            if (platform.provider == "dashscope") {
                                IconButton(
                                    enabled = !busy,
                                    modifier = Modifier.size(34.dp),
                                    onClick = { onImportBailian(platform.id) },
                                ) {
                                    Icon(
                                        Icons.Rounded.CloudSync,
                                        contentDescription = "同步百炼",
                                        tint = MaterialTheme.colorScheme.primary,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                            IconButton(
                                onClick = { onEditPlatform(platform) },
                                enabled = !busy,
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(Icons.Rounded.Edit, contentDescription = "编辑", modifier = Modifier.size(18.dp))
                            }
                            IconButton(
                                onClick = { onDeletePlatform(platform) },
                                enabled = !busy,
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(
                                    Icons.Rounded.Delete,
                                    contentDescription = "删除",
                                    tint = MaterialTheme.colorScheme.error,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    },
                )
            }
        }
    }

    FlDataTable(
        label = "平台",
        data = data.platforms,
        columns = platformColumns,
        getRowId = { it.id },
        filters = platformFilters,
        searchText = { p -> "${p.name} ${p.provider} ${p.baseUrl.orEmpty()}" },
        searchPlaceholder = "搜索平台名称、服务商或地址",
        action = if (canManage) {
            {
                FilledTonalButton(
                    onClick = onCreatePlatform,
                    enabled = !busy,
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                    modifier = Modifier.height(42.dp),
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(17.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("新增", style = MaterialTheme.typography.labelLarge)
                }
            }
        } else null,
    )
}
