package com.agentreact.android.ui.models

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CloudSync
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.ModelConsoleResponse
import com.agentreact.android.core.network.ModelCreateRequest
import com.agentreact.android.core.network.ModelUpdateRequest
import com.agentreact.android.core.network.ModelViewItem
import com.agentreact.android.core.network.PlatformViewItem
import com.agentreact.android.core.network.ProviderViewItem
import com.agentreact.android.core.network.RoleViewItem
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter
import com.agentreact.android.ui.theme.FlTonalCard
import kotlinx.coroutines.launch

private enum class ModelConsoleTab(val label: String) {
    ROLES("职责默认"),
    MODELS("模型列表"),
    PLATFORMS("模型平台"),
}

private fun modelKindLabel(kind: String): String = when (kind) {
    "chat" -> "对话"
    "embedding" -> "向量"
    "rerank" -> "重排"
    "asr" -> "语音识别"
    "tts" -> "语音合成"
    "vision" -> "视觉"
    else -> kind
}

private fun formatQuota(remaining: Long?, total: Long?, unit: String?, exhausted: Boolean): String? {
    if (exhausted) return "已耗尽"
    if (total == null || remaining == null) return null
    val suffix = when (unit) {
        "tokens" -> "tokens"
        "chars" -> "字"
        "seconds" -> "秒"
        else -> unit.orEmpty()
    }
    return "$remaining / $total $suffix".trim()
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun ModelsScreen(
    apiClient: AgentApiClient,
    onOpenDrawer: () -> Unit = {},
    onCatalogMutated: () -> Unit,
    embedded: Boolean = false,
    refreshTrigger: Int = 0,
) {
    val scope = rememberCoroutineScope()
    var activeTab by remember { mutableStateOf(ModelConsoleTab.ROLES) }
    var console by remember { mutableStateOf<ModelConsoleResponse?>(null) }
    var loading by remember { mutableStateOf(true) }
    var busy by remember { mutableStateOf(false) }
    var feedback by remember { mutableStateOf<String?>(null) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    var editingRole by remember { mutableStateOf<RoleViewItem?>(null) }
    var editingPlatform by remember { mutableStateOf<PlatformViewItem?>(null) }
    var creatingPlatform by remember { mutableStateOf(false) }
    var deletingPlatform by remember { mutableStateOf<PlatformViewItem?>(null) }
    var editingModel by remember { mutableStateOf<ModelViewItem?>(null) }
    var creatingModel by remember { mutableStateOf(false) }
    var deletingModel by remember { mutableStateOf<ModelViewItem?>(null) }

    fun reload(silent: Boolean = false) {
        scope.launch {
            if (!silent) loading = true
            errorMsg = null
            runCatching { apiClient.fetchModelConsole() }
                .onSuccess { console = it }
                .onFailure { errorMsg = it.message ?: "加载模型配置失败" }
            loading = false
        }
    }

    LaunchedEffect(refreshTrigger) {
        reload(silent = refreshTrigger > 0 && console != null)
    }

    val canManage = console?.canManage == true
    val platformMap = remember(console) {
        console?.platforms.orEmpty().associateBy { it.id }
    }
    val modelMap = remember(console) {
        console?.models.orEmpty().associateBy { it.id }
    }

    val content: @Composable (PaddingValues) -> Unit = { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .padding(horizontal = 16.dp),
        ) {
            SingleChoiceSegmentedButtonRow(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = 8.dp),
            ) {
                ModelConsoleTab.entries.forEachIndexed { idx, tab ->
                    SegmentedButton(
                        selected = activeTab == tab,
                        onClick = { activeTab = tab },
                        shape = SegmentedButtonDefaults.itemShape(
                            index = idx,
                            count = ModelConsoleTab.entries.size,
                        ),
                    ) {
                        Text(tab.label, maxLines = 1)
                    }
                }
            }

            feedback?.let { msg ->
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.7f),
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(bottom = 8.dp),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = msg,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onPrimaryContainer,
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = { feedback = null }) { Text("关闭") }
                    }
                }
            }

            errorMsg?.let { err ->
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.errorContainer.copy(alpha = 0.8f),
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(bottom = 8.dp),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = err,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onErrorContainer,
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = { errorMsg = null }) { Text("关闭") }
                    }
                }
            }

            if (loading && console == null) {
                Box(
                    modifier = Modifier.fillMaxSize(),
                    contentAlignment = Alignment.Center,
                ) {
                    CircularProgressIndicator()
                }
            } else {
                val data = console
                if (data == null) {
                    Box(
                        modifier = Modifier.fillMaxSize(),
                        contentAlignment = Alignment.Center,
                    ) {
                        OutlinedButton(onClick = { reload() }) { Text("重新加载") }
                    }
                } else {
                    when (activeTab) {
                        ModelConsoleTab.ROLES -> {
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
                                items(data.roles, key = { it.role }) { role ->
                                    val boundModel = modelMap[role.modelId]
                                    val displayLabel = boundModel?.displayName ?: role.modelId.ifBlank { "未配置" }
                                    FlTonalCard(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .clip(RoundedCornerShape(22.dp))
                                            .clickable(enabled = canManage && !busy) {
                                                editingRole = role
                                            },
                                    ) {
                                        Row(
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .padding(horizontal = 16.dp, vertical = 14.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            Icon(
                                                imageVector = Icons.Rounded.Tune,
                                                contentDescription = null,
                                                tint = MaterialTheme.colorScheme.primary,
                                                modifier = Modifier.size(20.dp),
                                            )
                                            Spacer(modifier = Modifier.width(12.dp))
                                            Column(modifier = Modifier.weight(1f)) {
                                                Row(
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                                ) {
                                                    Text(
                                                        text = role.label,
                                                        style = MaterialTheme.typography.titleSmall,
                                                        fontWeight = FontWeight.SemiBold,
                                                    )
                                                    Surface(
                                                        shape = RoundedCornerShape(6.dp),
                                                        color = MaterialTheme.colorScheme.secondaryContainer,
                                                    ) {
                                                        Text(
                                                            text = modelKindLabel(role.kind),
                                                            style = MaterialTheme.typography.labelSmall,
                                                            color = MaterialTheme.colorScheme.onSecondaryContainer,
                                                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                                        )
                                                    }
                                                }
                                                Spacer(modifier = Modifier.height(3.dp))
                                                Text(
                                                    text = displayLabel,
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                            if (canManage) {
                                                Text(
                                                    text = "切换",
                                                    style = MaterialTheme.typography.labelMedium,
                                                    color = MaterialTheme.colorScheme.primary,
                                                    fontWeight = FontWeight.Medium,
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        ModelConsoleTab.MODELS -> {
                            val kindOptions = remember(data.models) {
                                data.models.map { it.kind }.distinct().map { it to modelKindLabel(it) }
                            }
                            val platformOptions = remember(data.platforms) {
                                data.platforms.map { it.id to it.name }
                            }
                            val statusOptions = remember {
                                listOf("enabled" to "已启用", "disabled" to "已停用")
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
                                        FlTableFilter<ModelViewItem>("status", "状态", statusOptions) {
                                            if (it.enabled) "enabled" else "disabled"
                                        },
                                    )
                                }
                            }
                            val modelColumns = remember(platformMap, canManage, busy) {
                                buildList<FlTableColumn<ModelViewItem>> {
                                    add(
                                        FlTableColumn(
                                            id = "name",
                                            header = "模型名称",
                                            width = 185.dp,
                                            sortKey = { it.displayName.lowercase() },
                                        ) { model ->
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
                                        FlTableColumn(
                                            id = "kind",
                                            header = "类型",
                                            width = 84.dp,
                                            sortKey = { it.kind },
                                        ) { model ->
                                            Surface(
                                                shape = RoundedCornerShape(6.dp),
                                                color = MaterialTheme.colorScheme.secondaryContainer,
                                            ) {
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
                                            id = "platform",
                                            header = "所属平台",
                                            width = 120.dp,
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
                                        FlTableColumn(
                                            id = "quota",
                                            header = "剩余额度",
                                            width = 136.dp,
                                            sortKey = { it.quotaRemaining ?: Long.MAX_VALUE },
                                        ) { model ->
                                            val quotaText = formatQuota(
                                                model.quotaRemaining,
                                                model.quotaTotal,
                                                model.quotaUnit,
                                                model.quotaExhausted,
                                            )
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
                                                Text(
                                                    text = "—",
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }
                                        },
                                    )
                                    add(
                                        FlTableColumn(
                                            id = "status",
                                            header = "启用",
                                            width = 76.dp,
                                            alignment = Alignment.Center,
                                            sortKey = { if (it.enabled) 0 else 1 },
                                        ) { model ->
                                            Switch(
                                                checked = model.enabled,
                                                enabled = canManage && !busy,
                                                onCheckedChange = { checked ->
                                                    scope.launch {
                                                        busy = true
                                                        errorMsg = null
                                                        runCatching {
                                                            apiClient.updateModel(
                                                                ModelUpdateRequest(
                                                                    id = model.id,
                                                                    displayName = model.displayName,
                                                                    upstreamName = model.upstreamName,
                                                                    platformId = model.platformId,
                                                                    kind = model.kind,
                                                                    enabled = checked,
                                                                    temperature = model.temperature,
                                                                    maxTokens = model.maxTokens,
                                                                    disableThinking = model.disableThinking,
                                                                    dimensions = model.dimensions,
                                                                ),
                                                            )
                                                        }.onSuccess {
                                                            feedback = if (checked) "已启用 ${model.displayName}" else "已停用 ${model.displayName}"
                                                            reload(silent = true)
                                                            onCatalogMutated()
                                                        }.onFailure {
                                                            errorMsg = it.message ?: "更新模型状态失败"
                                                        }
                                                        busy = false
                                                    }
                                                },
                                            )
                                        },
                                    )
                                    if (canManage) {
                                        add(
                                            FlTableColumn(
                                                id = "actions",
                                                header = "操作",
                                                width = 96.dp,
                                                alignment = Alignment.CenterEnd,
                                            ) { model ->
                                                Row(
                                                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                ) {
                                                    IconButton(
                                                        onClick = { editingModel = model },
                                                        enabled = !busy,
                                                        modifier = Modifier.size(34.dp),
                                                    ) {
                                                        Icon(
                                                            imageVector = Icons.Rounded.Edit,
                                                            contentDescription = "编辑",
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                    IconButton(
                                                        onClick = { deletingModel = model },
                                                        enabled = !busy,
                                                        modifier = Modifier.size(34.dp),
                                                    ) {
                                                        Icon(
                                                            imageVector = Icons.Rounded.Delete,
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
                                            onClick = { creatingModel = true },
                                            enabled = !busy,
                                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                                            modifier = Modifier.height(42.dp),
                                        ) {
                                            Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(17.dp))
                                            Spacer(modifier = Modifier.width(4.dp))
                                            Text("新增", style = MaterialTheme.typography.labelLarge)
                                        }
                                    }
                                } else {
                                    null
                                },
                            )
                        }

                        ModelConsoleTab.PLATFORMS -> {
                            val providerOptions = remember(data.platforms, data.providers) {
                                data.platforms.map { it.provider }.distinct().map { p ->
                                    p to (data.providers.firstOrNull { it.name == p }?.label ?: p)
                                }
                            }
                            val platformFilters = remember(providerOptions) {
                                if (providerOptions.size > 1) {
                                    listOf(FlTableFilter<PlatformViewItem>("provider", "服务商", providerOptions) { it.provider })
                                } else {
                                    emptyList()
                                }
                            }
                            val modelCountByPlatform = remember(data.models) {
                                data.models.groupingBy { it.platformId }.eachCount()
                            }
                            val platformColumns = remember(data.providers, modelCountByPlatform, canManage, busy) {
                                buildList<FlTableColumn<PlatformViewItem>> {
                                    add(
                                        FlTableColumn(
                                            id = "name",
                                            header = "平台名称",
                                            width = 150.dp,
                                            sortKey = { it.name.lowercase() },
                                        ) { platform ->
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
                                        FlTableColumn(
                                            id = "provider",
                                            header = "服务商",
                                            width = 110.dp,
                                            sortKey = { it.provider },
                                        ) { platform ->
                                            val providerLabel = data.providers.firstOrNull { it.name == platform.provider }?.label
                                                ?: platform.provider
                                            Surface(
                                                shape = RoundedCornerShape(6.dp),
                                                color = MaterialTheme.colorScheme.secondaryContainer,
                                            ) {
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
                                        FlTableColumn(
                                            id = "count",
                                            header = "模型数",
                                            width = 76.dp,
                                            alignment = Alignment.Center,
                                            sortKey = { modelCountByPlatform[it.id] ?: 0 },
                                        ) { platform ->
                                            Text(
                                                text = "${modelCountByPlatform[platform.id] ?: 0}",
                                                style = MaterialTheme.typography.bodySmall,
                                                fontWeight = FontWeight.Medium,
                                            )
                                        },
                                    )
                                    add(
                                        FlTableColumn(
                                            id = "baseUrl",
                                            header = "接口地址",
                                            width = 200.dp,
                                            sortKey = { it.baseUrl.orEmpty() },
                                        ) { platform ->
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
                                            FlTableColumn(
                                                id = "actions",
                                                header = "操作",
                                                width = 132.dp,
                                                alignment = Alignment.CenterEnd,
                                            ) { platform ->
                                                Row(
                                                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                ) {
                                                    if (platform.provider == "dashscope") {
                                                        IconButton(
                                                            enabled = !busy,
                                                            modifier = Modifier.size(34.dp),
                                                            onClick = {
                                                                scope.launch {
                                                                    busy = true
                                                                    errorMsg = null
                                                                    runCatching { apiClient.importBailianModels(platform.id) }
                                                                        .onSuccess { res ->
                                                                            feedback = "已同步百炼目录，新增 ${res.addedModels} 个模型"
                                                                            reload(silent = true)
                                                                            onCatalogMutated()
                                                                        }
                                                                        .onFailure {
                                                                            errorMsg = it.message ?: "同步百炼模型失败"
                                                                        }
                                                                    busy = false
                                                                }
                                                            },
                                                        ) {
                                                            Icon(
                                                                imageVector = Icons.Rounded.CloudSync,
                                                                contentDescription = "同步百炼",
                                                                tint = MaterialTheme.colorScheme.primary,
                                                                modifier = Modifier.size(18.dp),
                                                            )
                                                        }
                                                    }
                                                    IconButton(
                                                        onClick = { editingPlatform = platform },
                                                        enabled = !busy,
                                                        modifier = Modifier.size(34.dp),
                                                    ) {
                                                        Icon(
                                                            imageVector = Icons.Rounded.Edit,
                                                            contentDescription = "编辑",
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                    IconButton(
                                                        onClick = { deletingPlatform = platform },
                                                        enabled = !busy,
                                                        modifier = Modifier.size(34.dp),
                                                    ) {
                                                        Icon(
                                                            imageVector = Icons.Rounded.Delete,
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
                                            onClick = { creatingPlatform = true },
                                            enabled = !busy,
                                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                                            modifier = Modifier.height(42.dp),
                                        ) {
                                            Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(17.dp))
                                            Spacer(modifier = Modifier.width(4.dp))
                                            Text("新增", style = MaterialTheme.typography.labelLarge)
                                        }
                                    }
                                } else {
                                    null
                                },
                            )
                        }
                    }
                }
            }
        }
    }

    if (embedded) {
        content(PaddingValues(0.dp))
    } else {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text("模型配置", fontWeight = FontWeight.SemiBold) },
                    navigationIcon = {
                        IconButton(onClick = onOpenDrawer) {
                            Icon(Icons.Rounded.Menu, contentDescription = "打开侧边栏")
                        }
                    },
                    actions = {
                        IconButton(onClick = { reload() }, enabled = !loading && !busy) {
                            Icon(Icons.Rounded.Refresh, contentDescription = "刷新")
                        }
                    },
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = MaterialTheme.colorScheme.surface,
                    ),
                )
            },
            content = content,
        )
    }

    // 1. 切换职责默认模型底部弹窗
    editingRole?.let { targetRole ->
        val candidates = console?.models.orEmpty().filter { it.enabled && it.kind == targetRole.kind }
        ModalBottomSheet(onDismissRequest = { editingRole = null }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 20.dp, vertical = 8.dp),
            ) {
                Text(
                    text = "选择「${targetRole.label}」默认模型",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(modifier = Modifier.height(12.dp))
                if (candidates.isEmpty()) {
                    Text(
                        text = "暂无可用的${modelKindLabel(targetRole.kind)}模型，请先在模型列表中启用",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(vertical = 16.dp),
                    )
                } else {
                    LazyColumn(
                        modifier = Modifier.heightIn(max = 380.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        items(candidates, key = { it.id }) { m ->
                            val selected = m.id == targetRole.modelId
                            Surface(
                                shape = RoundedCornerShape(14.dp),
                                color = if (selected) {
                                    MaterialTheme.colorScheme.primaryContainer
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainerLow
                                },
                                border = if (selected) BorderStroke(1.dp, MaterialTheme.colorScheme.primary) else null,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(14.dp))
                                    .clickable(enabled = !busy) {
                                        editingRole = null
                                        scope.launch {
                                            busy = true
                                            errorMsg = null
                                            runCatching { apiClient.setDefaultModelRole(targetRole.role, m.id) }
                                                .onSuccess {
                                                    feedback = "已将「${targetRole.label}」设为 ${m.displayName}"
                                                    reload(silent = true)
                                                    onCatalogMutated()
                                                }
                                                .onFailure {
                                                    errorMsg = it.message ?: "保存职责默认模型失败"
                                                }
                                            busy = false
                                        }
                                    },
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = 14.dp, vertical = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text(
                                            text = m.displayName,
                                            style = MaterialTheme.typography.bodyMedium,
                                            fontWeight = FontWeight.Medium,
                                        )
                                        Text(
                                            text = "${platformMap[m.platformId]?.name ?: ""} · ${m.upstreamName}",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                    if (selected) {
                                        Icon(
                                            imageVector = Icons.Rounded.Check,
                                            contentDescription = "当前默认",
                                            tint = MaterialTheme.colorScheme.primary,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
                Spacer(modifier = Modifier.height(16.dp))
            }
        }
    }

    // 2. 新增 / 编辑平台弹窗
    if (creatingPlatform || editingPlatform != null) {
        PlatformEditorDialog(
            initial = editingPlatform,
            providers = console?.providers.orEmpty(),
            busy = busy,
            onDismiss = {
                creatingPlatform = false
                editingPlatform = null
            },
            onSave = { name, provider, baseUrl, apiKey, clearKey ->
                val target = editingPlatform
                scope.launch {
                    busy = true
                    errorMsg = null
                    val result = runCatching {
                        if (target == null) {
                            apiClient.createPlatform(name, provider, baseUrl, apiKey)
                        } else {
                            apiClient.updatePlatform(target.id, name, provider, baseUrl, apiKey, clearKey)
                        }
                    }
                    result.onSuccess {
                        creatingPlatform = false
                        editingPlatform = null
                        feedback = if (target == null) "已新增平台 $name" else "已更新平台 $name"
                        reload(silent = true)
                        onCatalogMutated()
                    }.onFailure {
                        errorMsg = it.message ?: "保存平台失败"
                    }
                    busy = false
                }
            },
        )
    }

    // 3. 新增 / 编辑模型弹窗
    if (creatingModel || editingModel != null) {
        ModelEditorDialog(
            initial = editingModel,
            platforms = console?.platforms.orEmpty(),
            providers = console?.providers.orEmpty(),
            busy = busy,
            onDismiss = {
                creatingModel = false
                editingModel = null
            },
            onSave = { displayName, upstreamName, platformId, kind, enabled, temperature, maxTokens, disableThinking, dimensions ->
                val target = editingModel
                scope.launch {
                    busy = true
                    errorMsg = null
                    val result = runCatching {
                        if (target == null) {
                            apiClient.createModel(
                                ModelCreateRequest(
                                    displayName = displayName,
                                    upstreamName = upstreamName,
                                    platformId = platformId,
                                    kind = kind,
                                    enabled = enabled,
                                    temperature = if (kind == "chat") temperature else null,
                                    maxTokens = if (kind == "chat") maxTokens else null,
                                    disableThinking = if (kind == "chat") disableThinking else false,
                                    dimensions = if (kind == "embedding") dimensions else null,
                                ),
                            )
                        } else {
                            apiClient.updateModel(
                                ModelUpdateRequest(
                                    id = target.id,
                                    displayName = displayName,
                                    upstreamName = upstreamName,
                                    platformId = platformId,
                                    kind = kind,
                                    enabled = enabled,
                                    temperature = if (kind == "chat") temperature else null,
                                    maxTokens = if (kind == "chat") maxTokens else null,
                                    disableThinking = if (kind == "chat") disableThinking else false,
                                    dimensions = if (kind == "embedding") dimensions else null,
                                ),
                            )
                        }
                    }
                    result.onSuccess {
                        creatingModel = false
                        editingModel = null
                        feedback = if (target == null) "已新增模型 $displayName" else "已更新模型 $displayName"
                        reload(silent = true)
                        onCatalogMutated()
                    }.onFailure {
                        errorMsg = it.message ?: "保存模型失败"
                    }
                    busy = false
                }
            },
        )
    }

    // 4. 删除确认弹窗
    deletingPlatform?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingPlatform = null },
            title = { Text("删除模型平台") },
            text = { Text("确认删除「${target.name}」吗？该操作会同时移除平台下不再被引用的模型。") },
            confirmButton = {
                TextButton(
                    enabled = !busy,
                    onClick = {
                        deletingPlatform = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching { apiClient.deletePlatform(target.id, force = false) }
                                .onSuccess {
                                    feedback = "已删除平台 ${target.name}"
                                    reload(silent = true)
                                    onCatalogMutated()
                                }
                                .onFailure { errorMsg = it.message ?: "删除平台失败" }
                            busy = false
                        }
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { deletingPlatform = null }) { Text("取消") }
            },
        )
    }

    deletingModel?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingModel = null },
            title = { Text("删除模型") },
            text = { Text("确认删除模型「${target.displayName}」吗？") },
            confirmButton = {
                TextButton(
                    enabled = !busy,
                    onClick = {
                        deletingModel = null
                        scope.launch {
                            busy = true
                            errorMsg = null
                            runCatching { apiClient.deleteModel(target.id, force = false) }
                                .onSuccess {
                                    feedback = "已删除模型 ${target.displayName}"
                                    reload(silent = true)
                                    onCatalogMutated()
                                }
                                .onFailure { errorMsg = it.message ?: "删除模型失败" }
                            busy = false
                        }
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { deletingModel = null }) { Text("取消") }
            },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PlatformEditorDialog(
    initial: PlatformViewItem?,
    providers: List<ProviderViewItem>,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (name: String, provider: String, baseUrl: String?, apiKey: String?, clearApiKey: Boolean) -> Unit,
) {
    val defaultProvider = initial?.provider ?: providers.firstOrNull()?.name ?: "dashscope"
    var name by remember(initial) { mutableStateOf(initial?.name.orEmpty()) }
    var provider by remember(initial) { mutableStateOf(defaultProvider) }
    var baseUrl by remember(initial) {
        mutableStateOf(
            initial?.baseUrl ?: providers.firstOrNull { it.name == defaultProvider }?.defaultBaseUrl.orEmpty(),
        )
    }
    var apiKey by remember(initial) { mutableStateOf("") }
    var clearKey by remember(initial) { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (initial == null) "新增模型平台" else "编辑模型平台") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("平台名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text("服务商类型", style = MaterialTheme.typography.labelMedium)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val list = providers.ifEmpty {
                        listOf(
                            ProviderViewItem("dashscope", "百炼"),
                            ProviderViewItem("openai", "OpenAI 兼容"),
                            ProviderViewItem("deepseek", "DeepSeek"),
                            ProviderViewItem("ollama", "Ollama"),
                        )
                    }
                    list.forEach { p ->
                        FilterChip(
                            selected = provider == p.name,
                            onClick = {
                                provider = p.name
                                if (initial == null && p.defaultBaseUrl.isNotBlank()) {
                                    baseUrl = p.defaultBaseUrl
                                }
                            },
                            label = { Text(p.label) },
                        )
                    }
                }
                OutlinedTextField(
                    value = baseUrl,
                    onValueChange = { baseUrl = it },
                    label = { Text("Base URL") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = apiKey,
                    onValueChange = {
                        apiKey = it
                        if (it.isNotBlank()) clearKey = false
                    },
                    label = {
                        Text(if (initial?.hasApiKey == true) "API Key（留空保留现有密钥）" else "API Key")
                    },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (initial?.hasApiKey == true) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("清除已保存的 API Key", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                        Switch(checked = clearKey, onCheckedChange = { clearKey = it; if (it) apiKey = "" })
                    }
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && name.isNotBlank(),
                onClick = { onSave(name, provider, baseUrl, apiKey, clearKey) },
            ) { Text("保存") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ModelEditorDialog(
    initial: ModelViewItem?,
    platforms: List<PlatformViewItem>,
    providers: List<ProviderViewItem>,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (
        displayName: String,
        upstreamName: String,
        platformId: String,
        kind: String,
        enabled: Boolean,
        temperature: Float?,
        maxTokens: Int?,
        disableThinking: Boolean,
        dimensions: Int?,
    ) -> Unit,
) {
    var displayName by remember(initial) { mutableStateOf(initial?.displayName.orEmpty()) }
    var upstreamName by remember(initial) { mutableStateOf(initial?.upstreamName.orEmpty()) }
    var platformId by remember(initial, platforms) {
        mutableStateOf(initial?.platformId ?: platforms.firstOrNull()?.id.orEmpty())
    }
    var kind by remember(initial) { mutableStateOf(initial?.kind ?: "chat") }
    var enabled by remember(initial) { mutableStateOf(initial?.enabled ?: true) }
    var temperatureText by remember(initial) { mutableStateOf(initial?.temperature?.toString().orEmpty()) }
    var maxTokensText by remember(initial) { mutableStateOf(initial?.maxTokens?.toString().orEmpty()) }
    var disableThinking by remember(initial) { mutableStateOf(initial?.disableThinking ?: false) }
    var dimensionsText by remember(initial) { mutableStateOf(initial?.dimensions?.toString() ?: "1024") }

    val selectedPlatform = platforms.firstOrNull { it.id == platformId }
    val supportedKinds = providers.firstOrNull { it.name == selectedPlatform?.provider }?.kinds
        ?.takeIf { it.isNotEmpty() }
        ?: listOf("chat", "embedding", "rerank", "asr", "tts", "vision")

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (initial == null) "新增模型" else "编辑模型") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = displayName,
                    onValueChange = { displayName = it },
                    label = { Text("展示名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = upstreamName,
                    onValueChange = { upstreamName = it },
                    label = { Text("上游模型标识（如 qwen-plus）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Text("所属平台", style = MaterialTheme.typography.labelMedium)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    platforms.forEach { p ->
                        FilterChip(
                            selected = platformId == p.id,
                            onClick = { platformId = p.id },
                            label = { Text(p.name) },
                        )
                    }
                }
                Text("模型类型", style = MaterialTheme.typography.labelMedium)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    supportedKinds.forEach { k ->
                        FilterChip(
                            selected = kind == k,
                            onClick = { kind = k },
                            label = { Text(modelKindLabel(k)) },
                        )
                    }
                }
                if (kind == "chat") {
                    OutlinedTextField(
                        value = temperatureText,
                        onValueChange = { temperatureText = it },
                        label = { Text("温度（0~2，留空默认）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = maxTokensText,
                        onValueChange = { maxTokensText = it },
                        label = { Text("最大输出 Token（留空默认）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("关闭深度思考", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                        Switch(checked = disableThinking, onCheckedChange = { disableThinking = it })
                    }
                } else if (kind == "embedding") {
                    OutlinedTextField(
                        value = dimensionsText,
                        onValueChange = { dimensionsText = it },
                        label = { Text("向量维度（如 1024）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("启用此模型", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                    Switch(checked = enabled, onCheckedChange = { enabled = it })
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && displayName.isNotBlank() && upstreamName.isNotBlank() && platformId.isNotBlank(),
                onClick = {
                    onSave(
                        displayName.trim(),
                        upstreamName.trim(),
                        platformId,
                        kind,
                        enabled,
                        temperatureText.trim().toFloatOrNull(),
                        maxTokensText.trim().toIntOrNull(),
                        disableThinking,
                        dimensionsText.trim().toIntOrNull(),
                    )
                },
            ) { Text("保存") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}
