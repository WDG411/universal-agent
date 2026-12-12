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
    val asrReady: Boolean = false,
    val asrSizeBytes: Long = 0L,
    val downloadedVoiceIds: Set<String> = emptySet(),
    val voiceSizesBytes: Map<String, Long> = emptyMap(),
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
 * 端侧离线语音模型与私有 ONNX 音色包管理器：
 * - 统一管理 `filesDir/voice_models/asr/sensevoice-small` 与 `filesDir/voice_models/tts/<voiceId>`；
 * - 支持带鉴权与 401 静默续期的流式下载、100ms 节流进度上报、可即时取消网络流、防 Zip Slip 原子解压与缓存清理。
 */
class LocalVoiceModelManager(
    context: Context,
    private val transport: AuthorizedHttpTransport,
    private val scope: CoroutineScope,
) {
    companion object {
        const val ASR_DOWNLOAD_KEY = "asr:sensevoice-small"
        private const val PROGRESS_THROTTLE_MS = 100L
        private val UNSAFE_ID_REGEX = Regex("[^a-zA-Z0-9._-]")

        fun formatByteSize(bytes: Long): String = when {
            bytes < 1024L -> "$bytes B"
            bytes < 1024L * 1024L -> "%.1f KB".format(bytes / 1024.0)
            bytes < 1024L * 1024L * 1024L -> "%.1f MB".format(bytes / (1024.0 * 1024.0))
            else -> "%.2f GB".format(bytes / (1024.0 * 1024.0 * 1024.0))
        }
    }

    private val rootDir = File(context.filesDir, "voice_models")
    private val asrDir = File(rootDir, "asr/sensevoice-small")
    private val ttsRootDir = File(rootDir, "tts")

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

    fun resolveReadyAsrDir(): File? = asrDir.takeIf { isAsrDirReady(it) }

    fun resolveReadyVoiceDir(voiceId: String): File? {
        if (voiceId.isBlank()) return null
        val dir = File(ttsRootDir, sanitizeId(voiceId))
        return dir.takeIf { isVoiceDirReady(it) }
    }

    fun downloadAsrModel() {
        if (!downloadActive.compareAndSet(false, true)) return
        downloadJob = scope.launch(Dispatchers.IO) {
            try {
                runDownloadAndExtract(
                    downloadKey = ASR_DOWNLOAD_KEY,
                    label = "SenseVoiceSmall 离线识别模型",
                    apiPath = "/voice/asr-model/download",
                    targetDir = asrDir,
                    validateReady = ::isAsrDirReady,
                )
            } finally {
                downloadActive.set(false)
            }
        }
    }

    fun downloadVoiceModel(voiceId: String, voiceName: String) {
        if (voiceId.isBlank() || !downloadActive.compareAndSet(false, true)) return
        val safeId = sanitizeId(voiceId)
        downloadJob = scope.launch(Dispatchers.IO) {
            try {
                runDownloadAndExtract(
                    downloadKey = "tts:$voiceId",
                    label = "音色「${voiceName.ifBlank { voiceId }}」",
                    apiPath = "/voice/download/$voiceId",
                    targetDir = File(ttsRootDir, safeId),
                    validateReady = ::isVoiceDirReady,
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

    fun deleteAsrModel() {
        scope.launch(Dispatchers.IO) {
            asrDir.deleteRecursively()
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
    }

    fun deleteVoiceModel(voiceId: String) {
        if (voiceId.isBlank()) return
        scope.launch(Dispatchers.IO) {
            File(ttsRootDir, sanitizeId(voiceId)).deleteRecursively()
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
    }

    fun clearAllModels() {
        val activeJob = downloadJob
        downloadJob = null
        scope.launch(Dispatchers.IO) {
            activeJob?.cancelAndJoin()
            downloadActive.set(false)
            rootDir.deleteRecursively()
            val snapshot = scanStorage()
            _state.value = snapshot
        }
    }

    fun clearError() {
        _state.update { it.copy(error = null) }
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
                throw IOException("模型包缺少必需的 .onnx 或词表文件")
            }

            targetDir.parentFile?.mkdirs()
            if (targetDir.exists()) targetDir.deleteRecursively()
            if (!stageDir.renameTo(targetDir)) {
                stageDir.copyRecursively(targetDir, overwrite = true)
                stageDir.deleteRecursively()
            }

            val snapshot = scanStorage()
            _state.value = snapshot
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

    private fun unzipSafely(zipFile: File, destDir: File) {
        val canonicalDest = destDir.canonicalPath + File.separator
        ZipInputStream(zipFile.inputStream().buffered()).use { zis ->
            var entry = zis.nextEntry
            while (entry != null) {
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
                        zis.copyTo(fos)
                    }
                }
                zis.closeEntry()
                entry = zis.nextEntry
            }
        }
    }

    private fun scanStorage(): LocalVoiceStorageState {
        val asrReady = isAsrDirReady(asrDir)
        val asrBytes = if (asrReady) directorySize(asrDir) else 0L

        val voiceSizes = linkedMapOf<String, Long>()
        if (ttsRootDir.isDirectory) {
            ttsRootDir.listFiles()?.forEach { child ->
                if (child.isDirectory && isVoiceDirReady(child)) {
                    voiceSizes[child.name] = directorySize(child)
                }
            }
        }
        val total = asrBytes + voiceSizes.values.sum()
        return LocalVoiceStorageState(
            runtimeLinked = OnDeviceSpeechRuntime.isLinked,
            asrReady = asrReady,
            asrSizeBytes = asrBytes,
            downloadedVoiceIds = voiceSizes.keys,
            voiceSizesBytes = voiceSizes,
            totalSizeBytes = total,
        )
    }

    private fun isAsrDirReady(dir: File): Boolean {
        if (!dir.isDirectory) return false
        val hasModel = File(dir, "model.int8.onnx").isFile ||
            File(dir, "model.onnx").isFile ||
            dir.walkTopDown().any { it.isFile && it.extension.equals("onnx", ignoreCase = true) }
        val hasTokens = File(dir, "tokens.txt").isFile ||
            dir.walkTopDown().any { it.isFile && it.name == "tokens.txt" }
        return hasModel && hasTokens
    }

    private fun isVoiceDirReady(dir: File): Boolean {
        if (!dir.isDirectory) return false
        return dir.walkTopDown().any { it.isFile && it.extension.equals("onnx", ignoreCase = true) }
    }

    private fun directorySize(dir: File): Long {
        if (!dir.exists()) return 0L
        return dir.walkTopDown().filter { it.isFile }.sumOf { it.length() }
    }

    private fun sanitizeId(raw: String): String =
        UNSAFE_ID_REGEX.replace(raw, "_")
}
