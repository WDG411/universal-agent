package com.agentreact.android.core.voice

import android.content.Context
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.RefreshResult
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.zip.ZipInputStream

data class LocalVoiceStorageState(
    val runtimeLinked: Boolean = false,
    val senseVoiceReady: Boolean = false,
    val senseVoiceSizeBytes: Long = 0L,
    val zipformerReady: Boolean = false,
    val zipformerSizeBytes: Long = 0L,
    val totalSizeBytes: Long = 0L,
    val activeDownloadKey: String? = null,
    val downloadLabel: String? = null,
    val downloadProgress: Float? = null,
    val error: String? = null,
) {
    val isDownloading: Boolean
        get() = activeDownloadKey != null
}

/**
 * 端侧 ASR 模型管理器（TTS 固定走服务端 GPU，仅管理端侧 ASR 模型）：
 * - `filesDir/voice_models/asr/streaming-zipformer`：流式 Zipformer（边说边出字）；
 * - `filesDir/voice_models/asr/sensevoice-small`：离线高精度 SenseVoiceSmall；
 * - 支持带鉴权与 401 静默续期的流式下载、100ms 节流进度上报、防 Zip Slip 原子解压与缓存清理。
 */
class LocalVoiceModelManager(
    context: Context,
    private val transport: AuthorizedHttpTransport,
    private val scope: CoroutineScope,
) {
    companion object {
        const val SENSEVOICE_DOWNLOAD_KEY = "asr:sensevoice-small"
        const val ZIPFORMER_DOWNLOAD_KEY = "asr:streaming-zipformer"
        private const val PROGRESS_THROTTLE_MS = 100L

        fun formatByteSize(bytes: Long): String = when {
            bytes < 1024L -> "$bytes B"
            bytes < 1024L * 1024L -> "%.1f KB".format(bytes / 1024.0)
            bytes < 1024L * 1024L * 1024L -> "%.1f MB".format(bytes / (1024.0 * 1024.0))
            else -> "%.2f GB".format(bytes / (1024.0 * 1024.0 * 1024.0))
        }
    }

    private val rootDir = File(context.filesDir, "voice_models")
    private val senseVoiceDir = File(rootDir, "asr/sensevoice-small")
    private val zipformerDir = File(rootDir, "asr/streaming-zipformer")

    private val _state = MutableStateFlow(
        LocalVoiceStorageState(runtimeLinked = OnDeviceSpeechRuntime.isLinked),
    )
    val state: StateFlow<LocalVoiceStorageState> = _state.asStateFlow()

    private val downloadActive = AtomicBoolean(false)
    private var downloadJob: Job? = null

    init {
        refreshStorageState()
    }

    fun refreshStorageState() {
        scope.launch(Dispatchers.IO) {
            val snapshot = scanStorage()
            _state.update { current ->
                snapshot.copy(
                    activeDownloadKey = current.activeDownloadKey,
                    downloadLabel = current.downloadLabel,
                    downloadProgress = current.downloadProgress,
                    error = current.error,
                )
            }
        }
    }

    fun resolveReadySenseVoiceDir(): File? = senseVoiceDir.takeIf { isSenseVoiceDirReady(it) }

    fun resolveReadyZipformerDir(): File? = zipformerDir.takeIf { isZipformerDirReady(it) }

    fun downloadSenseVoiceModel() {
        if (!downloadActive.compareAndSet(false, true)) return
        downloadJob = scope.launch(Dispatchers.IO) {
            try {
                runDownloadAndExtract(
                    downloadKey = SENSEVOICE_DOWNLOAD_KEY,
                    label = "SenseVoiceSmall 离线识别模型",
                    apiPath = "/voice/asr-model/download",
                    targetDir = senseVoiceDir,
                    validateReady = ::isSenseVoiceDirReady,
                )
            } finally {
                downloadActive.set(false)
            }
        }
    }

    fun downloadZipformerModel() {
        if (!downloadActive.compareAndSet(false, true)) return
        downloadJob = scope.launch(Dispatchers.IO) {
            try {
                runDownloadAndExtract(
                    downloadKey = ZIPFORMER_DOWNLOAD_KEY,
                    label = "Streaming Zipformer 流式识别模型",
                    apiPath = "/voice/asr-model/streaming-zipformer/download",
                    targetDir = zipformerDir,
                    validateReady = ::isZipformerDirReady,
                )
            } finally {
                downloadActive.set(false)
            }
        }
    }

    fun cancelActiveDownload() {
        downloadJob?.cancel()
        downloadJob = null
        downloadActive.set(false)
        _state.update {
            it.copy(
                activeDownloadKey = null,
                downloadLabel = null,
                downloadProgress = null,
            )
        }
    }

    fun deleteSenseVoiceModel() {
        val jobToCancel = if (_state.value.activeDownloadKey == SENSEVOICE_DOWNLOAD_KEY) {
            downloadJob.also { downloadJob = null }
        } else {
            null
        }
        scope.launch(Dispatchers.IO) {
            if (jobToCancel != null) {
                jobToCancel.cancelAndJoin()
                downloadActive.set(false)
                _state.update {
                    it.copy(activeDownloadKey = null, downloadLabel = null, downloadProgress = null)
                }
            }
            senseVoiceDir.deleteRecursively()
            publishStorageRefresh()
        }
    }

    fun deleteZipformerModel() {
        val jobToCancel = if (_state.value.activeDownloadKey == ZIPFORMER_DOWNLOAD_KEY) {
            downloadJob.also { downloadJob = null }
        } else {
            null
        }
        scope.launch(Dispatchers.IO) {
            if (jobToCancel != null) {
                jobToCancel.cancelAndJoin()
                downloadActive.set(false)
                _state.update {
                    it.copy(activeDownloadKey = null, downloadLabel = null, downloadProgress = null)
                }
            }
            zipformerDir.deleteRecursively()
            publishStorageRefresh()
        }
    }

    fun clearAllModels() {
        val activeJob = downloadJob
        downloadJob = null
        scope.launch(Dispatchers.IO) {
            activeJob?.cancelAndJoin()
            downloadActive.set(false)
            rootDir.deleteRecursively()
            _state.value = scanStorage()
        }
    }

    fun clearError() {
        _state.update { it.copy(error = null) }
    }

    private fun publishStorageRefresh() {
        val snapshot = scanStorage()
        _state.update {
            snapshot.copy(
                activeDownloadKey = it.activeDownloadKey,
                downloadLabel = it.downloadLabel,
                downloadProgress = it.downloadProgress,
                error = null,
            )
        }
    }

    private suspend fun runDownloadAndExtract(
        downloadKey: String,
        label: String,
        apiPath: String,
        targetDir: File,
        validateReady: (File) -> Boolean,
    ) = withContext(Dispatchers.IO) {
        _state.update {
            it.copy(
                activeDownloadKey = downloadKey,
                downloadLabel = label,
                downloadProgress = 0f,
                error = null,
            )
        }
        val tmpZip = File(rootDir, "tmp_${System.currentTimeMillis()}.zip")
        val stageDir = File(rootDir, "stage_${System.currentTimeMillis()}")
        try {
            rootDir.mkdirs()
            downloadZipWithAuthRetry(apiPath, tmpZip) { fraction ->
                _state.update { current ->
                    if (current.activeDownloadKey == downloadKey) {
                        current.copy(downloadProgress = fraction)
                    } else {
                        current
                    }
                }
            }
            ensureActive()

            _state.update {
                it.copy(downloadLabel = "正在解压 $label…", downloadProgress = null)
            }
            stageDir.mkdirs()
            unzipSafely(tmpZip, stageDir)
            if (!validateReady(stageDir)) {
                throw IOException("模型包缺少必需的 .onnx 或 tokens.txt 文件")
            }

            targetDir.parentFile?.mkdirs()
            if (targetDir.exists()) targetDir.deleteRecursively()
            if (!stageDir.renameTo(targetDir)) {
                stageDir.copyRecursively(targetDir, overwrite = true)
                stageDir.deleteRecursively()
            }

            _state.value = scanStorage()
        } catch (err: CancellationException) {
            stageDir.deleteRecursively()
            throw err
        } catch (err: Throwable) {
            stageDir.deleteRecursively()
            if (!currentCoroutineContext().isActive) {
                throw CancellationException("模型下载已取消", err)
            }
            val snapshot = scanStorage()
            _state.value = snapshot.copy(
                error = err.message?.takeIf { it.isNotBlank() } ?: "下载 $label 失败",
            )
        } finally {
            tmpZip.delete()
            if (stageDir.exists()) stageDir.deleteRecursively()
        }
    }

    private suspend fun downloadZipWithAuthRetry(
        apiPath: String,
        destFile: File,
        onProgress: (Float?) -> Unit,
    ) {
        var retried = false
        while (true) {
            currentCoroutineContext().ensureActive()
            val req = transport.buildAuthorizedGetRequest(apiPath, accept = "application/zip")
            val call = transport.streamClient.newCall(req)
            val cancelHandle = currentCoroutineContext()[Job]?.invokeOnCompletion { cause ->
                if (cause != null) {
                    call.cancel()
                }
            }
            try {
                call.execute().use { resp ->
                    if (resp.code == 401 && !retried) {
                        retried = true
                        when (transport.refreshSessionBlocking()) {
                            RefreshResult.Refreshed -> return@use
                            RefreshResult.Unauthorized -> {
                                transport.notifySessionExpired()
                                throw IOException("登录已过期，请重新登录后再下载模型")
                            }
                            RefreshResult.NetworkError -> {
                                throw IOException("网络异常，暂时无法刷新登录状态，请稍后重试")
                            }
                        }
                    }
                    if (!resp.isSuccessful) {
                        val detail = resp.body?.string()?.take(200).orEmpty()
                        throw IOException(
                            if (resp.code == 503) "服务端模型尚未就绪，请稍后再试"
                            else "下载失败（HTTP ${resp.code}）${if (detail.isNotBlank()) "：$detail" else ""}",
                        )
                    }
                    val body = resp.body ?: throw IOException("服务端返回空响应体")
                    val totalBytes = body.contentLength()
                    var downloaded = 0L
                    var lastProgressMs = 0L
                    val buf = ByteArray(32 * 1024)
                    body.byteStream().use { input ->
                        FileOutputStream(destFile).use { output ->
                            while (true) {
                                currentCoroutineContext().ensureActive()
                                val read = input.read(buf)
                                if (read <= 0) break
                                output.write(buf, 0, read)
                                downloaded += read
                                val now = System.currentTimeMillis()
                                val completed = totalBytes > 0L && downloaded >= totalBytes
                                if (now - lastProgressMs >= PROGRESS_THROTTLE_MS || completed) {
                                    lastProgressMs = now
                                    if (totalBytes > 0L) {
                                        onProgress((downloaded.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f))
                                    } else {
                                        onProgress(null)
                                    }
                                }
                            }
                        }
                    }
                    return
                }
            } finally {
                cancelHandle?.dispose()
            }
        }
    }

    private suspend fun unzipSafely(zipFile: File, destDir: File) {
        val canonicalDest = destDir.canonicalPath + File.separator
        val buffer = ByteArray(32 * 1024)
        ZipInputStream(zipFile.inputStream().buffered()).use { zis ->
            var entry = zis.nextEntry
            while (entry != null) {
                currentCoroutineContext().ensureActive()
                val outFile = File(destDir, entry.name)
                val canonicalOut = outFile.canonicalPath
                if (!canonicalOut.startsWith(canonicalDest)) {
                    throw IOException("检测到非法压缩包路径：${entry.name}")
                }
                if (entry.isDirectory) {
                    outFile.mkdirs()
                } else {
                    outFile.parentFile?.mkdirs()
                    FileOutputStream(outFile).use { fos ->
                        while (true) {
                            currentCoroutineContext().ensureActive()
                            val read = zis.read(buffer)
                            if (read <= 0) break
                            fos.write(buffer, 0, read)
                        }
                    }
                }
                zis.closeEntry()
                entry = zis.nextEntry
            }
        }
    }

    private fun scanStorage(): LocalVoiceStorageState {
        val svReady = isSenseVoiceDirReady(senseVoiceDir)
        val svBytes = if (svReady) directorySize(senseVoiceDir) else 0L
        val zfReady = isZipformerDirReady(zipformerDir)
        val zfBytes = if (zfReady) directorySize(zipformerDir) else 0L
        return LocalVoiceStorageState(
            runtimeLinked = OnDeviceSpeechRuntime.isLinked,
            senseVoiceReady = svReady,
            senseVoiceSizeBytes = svBytes,
            zipformerReady = zfReady,
            zipformerSizeBytes = zfBytes,
            totalSizeBytes = svBytes + zfBytes,
        )
    }

    private fun isSenseVoiceDirReady(dir: File): Boolean {
        if (!dir.isDirectory) return false
        val hasModel = File(dir, "model.int8.onnx").isFile ||
            File(dir, "model.onnx").isFile ||
            dir.walkTopDown().any { it.isFile && it.extension.equals("onnx", ignoreCase = true) }
        val hasTokens = dir.walkTopDown().any { it.isFile && it.name == "tokens.txt" }
        return hasModel && hasTokens
    }

    private fun isZipformerDirReady(dir: File): Boolean {
        if (!dir.isDirectory) return false
        val files = dir.walkTopDown().filter { it.isFile }.toList()
        val hasEncoder = files.any { it.name.startsWith("encoder") && it.extension.equals("onnx", ignoreCase = true) }
        val hasDecoder = files.any { it.name.startsWith("decoder") && it.extension.equals("onnx", ignoreCase = true) }
        val hasJoiner = files.any { it.name.startsWith("joiner") && it.extension.equals("onnx", ignoreCase = true) }
        val hasTokens = files.any { it.name == "tokens.txt" }
        return hasEncoder && hasDecoder && hasJoiner && hasTokens
    }

    private fun directorySize(dir: File): Long {
        if (!dir.exists()) return 0L
        return dir.walkTopDown().filter { it.isFile }.sumOf { it.length() }
    }
}
