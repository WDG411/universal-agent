package com.agentreact.android.ui.knowledge

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.UploadFile
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuAnchorType
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.media.AttachmentMessageComposer
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.KnowledgeDocumentItem
import com.agentreact.android.core.network.KnowledgeRetrievalConfig
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.ui.models.ModelPickerOption
import com.agentreact.android.ui.models.ModelRolePickerSheet
import com.agentreact.android.ui.models.ModelRoleSelectorCard
import com.agentreact.android.ui.theme.FeedbackBanners
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlSectionHeader
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter
import com.agentreact.android.ui.theme.FlTonalCard
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.SegmentedPillTabs
import com.agentreact.android.ui.theme.ThemeToggleButton
import kotlin.math.roundToInt

private fun docStatusLabel(doc: KnowledgeDocumentItem): String = when (doc.status) {
    "ready" -> "已就绪"
    "processing" -> when (doc.ingestStage) {
        "parsing" -> if (doc.pagesTotal != null && doc.pagesTotal > 0) {
            "解析中 ${doc.pagesDone ?: 0}/${doc.pagesTotal}"
        } else "解析中"
        "indexing" -> "索引中"
        else -> "排队中"
    }
    "uploaded" -> "待入库"
    "failed" -> "失败"
    else -> doc.status
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun KnowledgeScreen(
    viewModel: KnowledgeViewModel,
    knowledgeBases: List<KnowledgeBaseItem>,
    modelCatalog: ModelMetaResponse? = null,
    onOpenDrawer: () -> Unit = {},
    embedded: Boolean = false,
) {
    val uiState by viewModel.state.collectAsState()
    val busy = uiState.action.busy
    val selectedKb = remember(knowledgeBases, uiState.selectedKbId) {
        knowledgeBases.firstOrNull { it.kbId == uiState.selectedKbId }
    }

    val uploadLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris: List<Uri> ->
        val kb = selectedKb ?: return@rememberLauncherForActivityResult
        viewModel.uploadDocuments(kb.kbId, uris)
    }

    val bodyContent: @Composable (PaddingValues) -> Unit = { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .padding(horizontal = 16.dp),
        ) {
            if (embedded) {
                Spacer(modifier = Modifier.height(8.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (selectedKb != null) {
                        IconButton(
                            onClick = { viewModel.selectKb(null) },
                            modifier = Modifier.size(36.dp),
                        ) {
                            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回知识库列表")
                        }
                        Text(
                            text = selectedKb.name,
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                    } else {
                        Column(modifier = Modifier.weight(1f)) {
                            FlSectionHeader(
                                title = "我的知识库",
                                subtitle = "共 ${knowledgeBases.size} 个知识库",
                            )
                        }
                        FilledTonalButton(
                            enabled = !busy,
                            onClick = { viewModel.openDialog(KnowledgeDialogState.CreateKb) },
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                        ) {
                            Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.width(4.dp))
                            Text("新建知识库")
                        }
                    }
                }
            }

            FeedbackBanners(
                notice = uiState.action.transientNotice,
                error = uiState.action.errorMessage,
                onDismissNotice = viewModel::dismissNotice,
                onDismissError = viewModel::dismissError,
                modifier = Modifier.padding(top = 8.dp),
            )

            Spacer(modifier = Modifier.height(8.dp))

            if (selectedKb == null) {
                KnowledgeBaseListSection(
                    knowledgeBases = knowledgeBases,
                    busy = busy,
                    onSelectKb = viewModel::selectKb,
                    onCreateKb = { viewModel.openDialog(KnowledgeDialogState.CreateKb) },
                    onEditKb = { viewModel.openDialog(KnowledgeDialogState.EditKb(it)) },
                    onDeleteKb = { viewModel.openDialog(KnowledgeDialogState.DeleteKb(it)) },
                )
            } else {
                SegmentedPillTabs(
                    items = KbDetailTab.entries,
                    selectedItem = uiState.detailTab,
                    labelProvider = { it.label },
                    onSelect = viewModel::selectDetailTab,
                    modifier = Modifier.padding(bottom = 8.dp),
                )

                when (uiState.detailTab) {
                    KbDetailTab.DOCUMENTS -> KnowledgeDocumentsTab(
                        kb = selectedKb,
                        busy = busy,
                        onUploadClick = { uploadLauncher.launch(arrayOf("*/*")) },
                        onToggleDoc = viewModel::toggleDocument,
                        onIngestOrRetryDoc = viewModel::ingestOrRetryDocument,
                        onDeleteDoc = { viewModel.openDialog(KnowledgeDialogState.DeleteDoc(it)) },
                    )

                    KbDetailTab.CONFIG -> KnowledgeConfigEditor(
                        kb = selectedKb,
                        modelCatalog = modelCatalog,
                        busy = busy,
                        onSave = { nextConfig -> viewModel.saveConfig(selectedKb.kbId, nextConfig) },
                    )

                    KbDetailTab.RETRIEVE -> KnowledgeRetrieveTab(
                        query = uiState.retrieveQuery,
                        retrieving = uiState.retrieving,
                        chunks = uiState.retrievedChunks,
                        onQueryChange = viewModel::updateRetrieveQuery,
                        onSearch = { viewModel.runRetrievePreview(selectedKb.kbId) },
                    )
                }
            }
        }
    }

    if (embedded) {
        bodyContent(PaddingValues(0.dp))
    } else {
        Scaffold(
            containerColor = MaterialTheme.colorScheme.background,
            topBar = {
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = MaterialTheme.colorScheme.background,
                    ),
                    navigationIcon = {
                        if (selectedKb != null) {
                            IconButton(onClick = { viewModel.selectKb(null) }) {
                                Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回知识库列表")
                            }
                        } else {
                            IconButton(onClick = onOpenDrawer) {
                                Icon(Icons.Rounded.Menu, contentDescription = "打开侧栏")
                            }
                        }
                    },
                    title = {
                        Column {
                            Text(
                                text = selectedKb?.name ?: "知识库",
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = if (selectedKb != null) {
                                    "${selectedKb.readyDocCount}/${selectedKb.documents.size} 份就绪文档"
                                } else {
                                    "创建、配置切块检索并挂载到对话"
                                },
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    },
                    actions = {
                        ThemeToggleButton(
                            onToggle = LocalOnToggleTheme.current,
                            size = 40.dp,
                            modifier = Modifier.padding(end = 6.dp),
                        )
                        if (selectedKb == null) {
                            FilledTonalButton(
                                enabled = !busy,
                                onClick = { viewModel.openDialog(KnowledgeDialogState.CreateKb) },
                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                                modifier = Modifier.padding(end = 8.dp),
                            ) {
                                Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(modifier = Modifier.width(4.dp))
                                Text("新建")
                            }
                        }
                    },
                )
            },
            content = bodyContent,
        )
    }

    KnowledgeDialogHost(
        dialog = uiState.dialog,
        busy = busy,
        onDismiss = viewModel::dismissDialog,
        onSaveKb = viewModel::saveKnowledgeBase,
        onDeleteKb = viewModel::deleteKnowledgeBase,
        onDeleteDoc = viewModel::deleteDocument,
    )
}

@Composable
private fun KnowledgeBaseListSection(
    knowledgeBases: List<KnowledgeBaseItem>,
    busy: Boolean,
    onSelectKb: (String) -> Unit,
    onCreateKb: () -> Unit,
    onEditKb: (KnowledgeBaseItem) -> Unit,
    onDeleteKb: (KnowledgeBaseItem) -> Unit,
) {
    if (knowledgeBases.isEmpty()) {
        FlTonalCard(modifier = Modifier.fillMaxWidth()) {
            Text(
                text = "暂无知识库",
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "新建知识库并上传 PDF、Markdown、Word 或文本文件，即可在对话与语音通话中实时检索引用",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(modifier = Modifier.height(12.dp))
            Button(enabled = !busy, onClick = onCreateKb) {
                Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.width(6.dp))
                Text("新建知识库")
            }
        }
        return
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        items(knowledgeBases, key = { it.kbId }) { kb ->
            var menuOpen by remember(kb.kbId) { mutableStateOf(false) }
            val processingCount = kb.documents.count { it.status == "processing" }
            val failedCount = kb.documents.count { it.status == "failed" }

            FlTonalCard(
                containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                onClick = { onSelectKb(kb.kbId) },
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Surface(
                        shape = RoundedCornerShape(12.dp),
                        color = MaterialTheme.colorScheme.primaryContainer,
                        modifier = Modifier.size(40.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.MenuBook,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onPrimaryContainer,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = kb.name,
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (kb.description.isNotBlank()) {
                            Text(
                                text = kb.description,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    Box {
                        IconButton(
                            onClick = { menuOpen = true },
                            modifier = Modifier.size(32.dp),
                        ) {
                            Icon(Icons.Rounded.MoreVert, contentDescription = "知识库操作", modifier = Modifier.size(18.dp))
                        }
                        DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                            DropdownMenuItem(
                                text = { Text("编辑名称与描述") },
                                leadingIcon = { Icon(Icons.Rounded.Edit, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onEditKb(kb)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("删除知识库", color = MaterialTheme.colorScheme.error) },
                                leadingIcon = {
                                    Icon(Icons.Rounded.Delete, contentDescription = null, tint = MaterialTheme.colorScheme.error)
                                },
                                onClick = {
                                    menuOpen = false
                                    onDeleteKb(kb)
                                },
                            )
                        }
                    }
                }

                Spacer(modifier = Modifier.height(10.dp))

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    KbBadge(text = "${kb.readyDocCount}/${kb.documents.size} 就绪文档", highlight = kb.readyDocCount > 0)
                    if (processingCount > 0) KbBadge(text = "$processingCount 处理中", highlight = true)
                    if (failedCount > 0) KbBadge(text = "$failedCount 失败", error = true)
                    Spacer(modifier = Modifier.weight(1f))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = "管理与策略",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        Icon(
                            imageVector = Icons.Rounded.ChevronRight,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun KnowledgeDocumentsTab(
    kb: KnowledgeBaseItem,
    busy: Boolean,
    onUploadClick: () -> Unit,
    onToggleDoc: (String, Boolean) -> Unit,
    onIngestOrRetryDoc: (KnowledgeDocumentItem) -> Unit,
    onDeleteDoc: (KnowledgeDocumentItem) -> Unit,
) {
    val statusFilters = remember {
        listOf(
            FlTableFilter<KnowledgeDocumentItem>(
                id = "status",
                label = "状态",
                options = listOf(
                    "ready" to "已就绪",
                    "processing" to "处理中",
                    "uploaded" to "待入库",
                    "failed" to "失败",
                ),
                valueOf = { it.status },
            ),
        )
    }
    val docColumns = remember(busy) {
        listOf<FlTableColumn<KnowledgeDocumentItem>>(
            FlTableColumn("name", "文档名称", 190.dp, sortKey = { it.name.lowercase() }) { doc ->
                Column {
                    Text(
                        text = doc.name,
                        style = MaterialTheme.typography.bodyMedium,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = if (!doc.errorMessage.isNullOrBlank()) {
                            doc.errorMessage
                        } else {
                            AttachmentMessageComposer.formatFileSize(doc.sizeBytes, emptyLabel = "-")
                        },
                        style = MaterialTheme.typography.labelSmall,
                        color = if (!doc.errorMessage.isNullOrBlank()) {
                            MaterialTheme.colorScheme.error
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            },
            FlTableColumn("status", "状态", 96.dp, sortKey = { it.status }) { doc ->
                KbBadge(
                    text = docStatusLabel(doc),
                    highlight = doc.status == "ready" || doc.status == "processing",
                    error = doc.status == "failed",
                )
            },
            FlTableColumn("chunks", "分块", 76.dp, sortKey = { it.childChunks }) { doc ->
                Text(
                    text = if (doc.childChunks > 0) "${doc.parentChunks}/${doc.childChunks}" else "-",
                    style = MaterialTheme.typography.bodySmall,
                )
            },
            FlTableColumn("enabled", "检索", 76.dp, sortKey = { it.enabled }) { doc ->
                Switch(
                    checked = doc.enabled,
                    enabled = !busy && doc.status == "ready",
                    onCheckedChange = { checked -> onToggleDoc(doc.docId, checked) },
                )
            },
            FlTableColumn("actions", "操作", 104.dp) { doc ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (doc.status == "uploaded" || doc.status == "failed") {
                        IconButton(enabled = !busy, onClick = { onIngestOrRetryDoc(doc) }) {
                            Icon(
                                imageVector = if (doc.status == "uploaded") Icons.Rounded.PlayArrow else Icons.Rounded.Refresh,
                                contentDescription = if (doc.status == "uploaded") "开始入库" else "重试入库",
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                    IconButton(enabled = !busy, onClick = { onDeleteDoc(doc) }) {
                        Icon(
                            Icons.Rounded.Delete,
                            contentDescription = "删除文档",
                            tint = MaterialTheme.colorScheme.error,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            },
        )
    }

    FlDataTable(
        label = "文档",
        data = kb.documents,
        columns = docColumns,
        filters = statusFilters,
        getRowId = { it.docId },
        searchText = { "${it.name} ${it.status}" },
        action = {
            FilledTonalButton(
                enabled = !busy,
                onClick = onUploadClick,
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
            ) {
                Icon(Icons.Rounded.UploadFile, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(modifier = Modifier.width(4.dp))
                Text("上传")
            }
        },
        modifier = Modifier.fillMaxSize(),
    )
}

@Composable
private fun KnowledgeRetrieveTab(
    query: String,
    retrieving: Boolean,
    chunks: List<com.agentreact.android.core.network.RetrievedChunkItem>,
    onQueryChange: (String) -> Unit,
    onSearch: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedTextField(
            value = query,
            onValueChange = onQueryChange,
            singleLine = true,
            shape = RoundedCornerShape(14.dp),
            placeholder = { Text("输入测试问题验证混合检索召回") },
            modifier = Modifier.weight(1f),
        )
        Button(
            enabled = !retrieving && query.isNotBlank(),
            onClick = onSearch,
        ) {
            if (retrieving) {
                CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
            } else {
                Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(18.dp))
            }
        }
    }

    Spacer(modifier = Modifier.height(10.dp))

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        items(chunks, key = { it.parentId }) { chunk ->
            FlTonalCard(modifier = Modifier.fillMaxWidth()) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = chunk.fileName,
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    KbBadge(text = "相关度 ${"%.2f".format(chunk.score)}", highlight = true)
                }
                if (chunk.sectionPath.isNotEmpty()) {
                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = chunk.sectionPath.joinToString(" / "),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
                Spacer(modifier = Modifier.height(6.dp))
                Text(
                    text = chunk.content,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

