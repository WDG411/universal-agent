package com.agentreact.android.ui.console.tabs

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.TtsEnginesResponse
import com.agentreact.android.ui.console.ConsoleStatusPill

@Composable
fun TtsTab(
    ttsEngines: TtsEnginesResponse?,
    loading: Boolean,
    busy: Boolean,
    onSwitchEngine: (String) -> Unit,
    onPowerEngine: (String) -> Unit,
) {
    if (loading && ttsEngines == null) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
        return
    }

    val live = ttsEngines?.live
    val activeEngine = ttsEngines?.activeEngine.orEmpty()
    val stopped = ttsEngines != null && (!ttsEngines.serviceActive || live?.status == "stopped")
    val transitioning = ttsEngines != null && !stopped && (
        live == null || !live.loaded || (live.engine != null && live.engine != activeEngine)
    )

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Surface(
                shape = RoundedCornerShape(14.dp),
                tonalElevation = 1.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(16.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "本地 GPU 语音引擎",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                        )
                        ConsoleStatusPill(
                            label = when {
                                live?.loaded == true && !transitioning && !stopped -> "运行中"
                                stopped -> "已停止"
                                transitioning -> "加载/切换中"
                                else -> "未就绪"
                            },
                            active = live?.loaded == true && !transitioning && !stopped,
                        )
                    }
                    Spacer(modifier = Modifier.height(6.dp))
                    Text(
                        text = if (transitioning) {
                            "正在切换并加载模型，状态每 2.5 秒自动刷新，完成后音色列表会自动同步。"
                        } else {
                            "本地 GPU 运行，平时不用语音可停止服务释放显存；启动或切换约需 20-45 秒。"
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = if (transitioning) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(modifier = Modifier.height(10.dp))
                    Text(
                        text = "当前模型：${live?.model ?: activeEngine.ifBlank { "—" }}",
                        style = MaterialTheme.typography.bodySmall,
                        fontWeight = FontWeight.Medium,
                    )
                    Text(
                        text = "采样率：${live?.sampleRate ?: 24000} Hz（原生 ${live?.nativeSampleRate ?: 24000} Hz）",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    if (!live?.speakers.isNullOrEmpty()) {
                        Text(
                            text = "已就绪音色：${live?.speakers?.joinToString(", ")}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Spacer(modifier = Modifier.height(12.dp))
                    if (stopped) {
                        Button(
                            onClick = { onPowerEngine("start") },
                            enabled = !busy,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("启动语音引擎")
                        }
                    } else {
                        OutlinedButton(
                            onClick = { onPowerEngine("stop") },
                            enabled = !busy && ttsEngines != null,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("停止服务（释放显存）")
                        }
                    }
                }
            }
        }

        items(ttsEngines?.engines.orEmpty(), key = { it.id }) { engine ->
            val isConfigured = engine.id == activeEngine
            val isLive = live?.loaded == true && engine.id == live.engine
            Surface(
                shape = RoundedCornerShape(14.dp),
                tonalElevation = if (isConfigured) 3.dp else 1.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = engine.id,
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                        )
                        if (engine.label.isNotBlank()) {
                            Text(
                                text = engine.label,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (!engine.available) {
                            Text(
                                text = "运行环境未安装",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                    }

                    if (isLive && !stopped && !transitioning) {
                        OutlinedButton(onClick = {}, enabled = false) {
                            Text("正在运行")
                        }
                    } else if (isConfigured && stopped) {
                        Button(
                            onClick = { onPowerEngine("start") },
                            enabled = engine.available && !busy,
                        ) {
                            Text("启动")
                        }
                    } else if (isConfigured) {
                        OutlinedButton(onClick = {}, enabled = false) {
                            Text("加载中")
                        }
                    } else {
                        Button(
                            onClick = { onSwitchEngine(engine.id) },
                            enabled = engine.available && !busy && !transitioning,
                        ) {
                            Text("切换")
                        }
                    }
                }
            }
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}
