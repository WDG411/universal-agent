package com.agentreact.android.core.update

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AgentApiClient
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.Call
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.TimeUnit

private const val RELEASE_API_URL =
    "https://api.github.com/repos/WDG411/universal-agent/releases/tags/android-dev"
private const val UPDATE_NOTIFICATION_CHANNEL_ID = "app_updates"
private const val UPDATE_NOTIFICATION_ID = 4102
private val ALLOWED_APK_HOSTS = setOf(
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
)

@Serializable
private data class GitHubReleaseResponse(
    val name: String = "",
    @SerialName("tag_name") val tagName: String = "",
    val body: String = "",
    @SerialName("published_at") val publishedAt: String = "",
    val assets: List<GitHubAsset> = emptyList(),
)

@Serializable
private data class GitHubAsset(
    val name: String = "",
    val size: Long = 0L,
    @SerialName("browser_download_url") val downloadUrl: String = "",
)

@Serializable
private data class BackendAndroidRelease(
    @SerialName("build_number") val buildNumber: Int = 0,
    @SerialName("version_name") val versionName: String = "",
    val title: String = "",
    val notes: String = "",
    @SerialName("apk_url") val apkUrl: String = "",
    @SerialName("apk_size_bytes") val apkSizeBytes: Long = 0L,
    val sha: String = "",
    @SerialName("published_at") val publishedAt: String = "",
)

data class UpdateInfo(
    val buildNumber: Int,
    val versionName: String,
    val title: String,
    val notes: String,
    val apkUrl: String,
    val apkSizeBytes: Long,
    val publishedAt: String,
)

sealed interface UpdateState {
    data object Idle : UpdateState
    data object Checking : UpdateState
    data class UpToDate(val currentVersion: String) : UpdateState
    data class Available(val info: UpdateInfo) : UpdateState
    data class Downloading(val info: UpdateInfo, val progress: Float, val downloadedBytes: Long) : UpdateState
    data class ReadyToInstall(val info: UpdateInfo, val apkFile: File, val needsPermissionHint: Boolean = false) : UpdateState
    data class Error(val message: String) : UpdateState
}

class AppUpdater(private val context: Context) {

    private val json = Json { ignoreUnknownKeys = true }
    private val client = OkHttpClient.Builder()
        .connectTimeout(20, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()

    private fun isTrustedApkUrl(url: String): Boolean {
        val parsed = url.trim().toHttpUrlOrNull() ?: return false
        return parsed.scheme == "https" && parsed.host.lowercase() in ALLOWED_APK_HOSTS
    }

    private fun BackendAndroidRelease.toUpdateInfoOrNull(): UpdateInfo? {
        if (buildNumber <= BuildConfig.VERSION_CODE || !isTrustedApkUrl(apkUrl)) return null
        return UpdateInfo(
            buildNumber = buildNumber,
            versionName = versionName.ifBlank { "0.1.$buildNumber" },
            title = title.ifBlank { "Build #$buildNumber" },
            notes = notes.trim(),
            apkUrl = apkUrl,
            apkSizeBytes = apkSizeBytes,
            publishedAt = publishedAt,
        )
    }

    /**
     * 优先查询后端 Webhook 缓存的最新版本，若后端尚未收到推送则自动回退到 GitHub Releases API。
     */
    suspend fun checkForUpdate(apiClient: AgentApiClient? = null): Result<UpdateInfo?> = withContext(Dispatchers.IO) {
        if (apiClient != null) {
            val fromBackend = runCatching {
                apiClient.executeAuthorized {
                    apiClient.buildAuthorizedGetRequest("/app/android-release/latest")
                }.use { resp ->
                    if (!resp.isSuccessful) return@use null
                    val raw = resp.body?.string()?.trim().orEmpty()
                    if (raw.isBlank() || raw == "null") return@use null
                    json.decodeFromString(BackendAndroidRelease.serializer(), raw).toUpdateInfoOrNull()
                }
            }.getOrNull()
            if (fromBackend != null) {
                return@withContext Result.success(fromBackend)
            }
        }
        checkGitHubRelease()
    }

    private suspend fun checkGitHubRelease(): Result<UpdateInfo?> = withContext(Dispatchers.IO) {
        runCatching {
            val request = Request.Builder()
                .url(RELEASE_API_URL)
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "UniversalAgent-Android/${BuildConfig.VERSION_NAME}")
                .build()

            client.newCall(request).execute().use { response ->
                if (!response.isSuccessful) {
                    error("检查更新失败（HTTP ${response.code}）")
                }
                val body = response.body?.string().orEmpty()
                val release = json.decodeFromString(GitHubReleaseResponse.serializer(), body)
                val apkAsset = release.assets.firstOrNull { it.name.endsWith(".apk", ignoreCase = true) }
                    ?: error("Release 中未找到 APK 附件")

                val remoteBuild = parseBuildNumber(release.name, release.body)
                if (remoteBuild <= BuildConfig.VERSION_CODE) {
                    return@runCatching null
                }

                UpdateInfo(
                    buildNumber = remoteBuild,
                    versionName = "0.1.$remoteBuild",
                    title = release.name.ifBlank { "Build #$remoteBuild" },
                    notes = release.body.trim(),
                    apkUrl = apkAsset.downloadUrl,
                    apkSizeBytes = apkAsset.size,
                    publishedAt = release.publishedAt,
                )
            }
        }
    }

    /**
     * 订阅后端 `/api/app/android-release/events` SSE 长连接，GitHub Actions 构建完成后秒级收到新版本通知。
     */
    suspend fun subscribeReleaseEvents(
        apiClient: AgentApiClient,
        onRelease: (UpdateInfo) -> Unit,
    ) = withContext(Dispatchers.IO) {
        var backoffMs = 3_000L
        while (currentCoroutineContext().isActive) {
            var activeCall: Call? = null
            val cancelHandle = currentCoroutineContext().job.invokeOnCompletion { activeCall?.cancel() }
            try {
                apiClient.executeAuthorized(
                    onCallCreated = { activeCall = it },
                    streaming = true,
                ) {
                    apiClient.buildAuthorizedGetRequest(
                        path = "/app/android-release/events",
                        accept = "text/event-stream",
                    )
                }.use { resp ->
                    if (!resp.isSuccessful) {
                        error("HTTP ${resp.code}")
                    }
                    backoffMs = 3_000L
                    val source = resp.body?.source() ?: return@use
                    var eventType = ""
                    val dataLines = StringBuilder()

                    while (currentCoroutineContext().isActive && !source.exhausted()) {
                        val line = source.readUtf8Line() ?: break
                        when {
                            line.startsWith("event:") -> eventType = line.removePrefix("event:").trim()
                            line.startsWith("data:") -> {
                                if (dataLines.isNotEmpty()) dataLines.append('\n')
                                dataLines.append(line.removePrefix("data:").trim())
                            }
                            line.isBlank() -> {
                                if (eventType == "release" && dataLines.isNotEmpty()) {
                                    runCatching {
                                        json.decodeFromString(
                                            BackendAndroidRelease.serializer(),
                                            dataLines.toString(),
                                        ).toUpdateInfoOrNull()
                                    }.getOrNull()?.let(onRelease)
                                }
                                eventType = ""
                                dataLines.setLength(0)
                            }
                        }
                    }
                }
            } catch (ce: CancellationException) {
                activeCall?.cancel()
                throw ce
            } catch (_: Throwable) {
                // 网络抖动或服务重启时指数退避重连
            } finally {
                cancelHandle.dispose()
                activeCall = null
            }
            delay(backoffMs)
            backoffMs = (backoffMs * 2).coerceAtMost(30_000L)
        }
    }

    suspend fun downloadApk(
        info: UpdateInfo,
        onProgress: (progress: Float, downloadedBytes: Long) -> Unit,
    ): Result<File> = withContext(Dispatchers.IO) {
        runCatching {
            require(isTrustedApkUrl(info.apkUrl)) { "不受信任的 APK 下载地址" }
            val updatesDir = File(context.cacheDir, "updates").apply { mkdirs() }
            val tempFile = File(updatesDir, "universal-agent-android-dev.apk.part")
            val targetFile = File(updatesDir, "universal-agent-android-dev.apk")

            val request = Request.Builder()
                .url(info.apkUrl)
                .header("User-Agent", "UniversalAgent-Android/${BuildConfig.VERSION_NAME}")
                .build()

            client.newCall(request).execute().use { response ->
                if (!response.isSuccessful) {
                    error("下载失败（HTTP ${response.code}）")
                }
                val body = response.body ?: error("响应体为空")
                val totalBytes = body.contentLength().takeIf { it > 0L } ?: info.apkSizeBytes

                body.byteStream().use { input ->
                    FileOutputStream(tempFile).use { output ->
                        val buffer = ByteArray(16 * 1024)
                        var downloaded = 0L
                        var lastReport = 0L
                        while (true) {
                            val read = input.read(buffer)
                            if (read == -1) break
                            output.write(buffer, 0, read)
                            downloaded += read
                            val now = System.currentTimeMillis()
                            if (now - lastReport >= 120L || downloaded == totalBytes) {
                                lastReport = now
                                val progress = if (totalBytes > 0L) {
                                    (downloaded.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f)
                                } else {
                                    0f
                                }
                                onProgress(progress, downloaded)
                            }
                        }
                        output.flush()
                    }
                }
            }

            if (targetFile.exists()) targetFile.delete()
            if (!tempFile.renameTo(targetFile)) {
                tempFile.copyTo(targetFile, overwrite = true)
                tempFile.delete()
            }
            targetFile
        }
    }

    /**
     * 发送系统通知栏提醒，点击通知直接拉起系统安装器安装已下载好的 APK。
     */
    fun showUpdateReadyNotification(info: UpdateInfo, apkFile: File) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) return
        }
        val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                UPDATE_NOTIFICATION_CHANNEL_ID,
                "应用更新",
                NotificationManager.IMPORTANCE_HIGH,
            ).apply {
                description = "新版本构建完成并自动下载后提醒安装"
            }
            manager.createNotificationChannel(channel)
        }

        val uri = FileProvider.getUriForFile(
            context,
            "${context.packageName}.fileprovider",
            apkFile,
        )
        val installIntent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val pendingIntent = PendingIntent.getActivity(
            context,
            info.buildNumber,
            installIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val notification = NotificationCompat.Builder(context, UPDATE_NOTIFICATION_CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setContentTitle("新版本 ${info.versionName} 已就绪")
            .setContentText("点击立即覆盖安装（${info.title}）")
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .setContentIntent(pendingIntent)
            .build()

        runCatching { manager.notify(UPDATE_NOTIFICATION_ID, notification) }
    }

    /**
     * Triggers Android system installer for the downloaded APK.
     * Returns true if installer launched, false if user was redirected to grant unknown-sources permission first.
     */
    fun installApk(apkFile: File): Boolean {
        if (!context.packageManager.canRequestPackageInstalls()) {
            val settingsIntent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:${context.packageName}"),
            ).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(settingsIntent)
            return false
        }

        val uri = FileProvider.getUriForFile(
            context,
            "${context.packageName}.fileprovider",
            apkFile,
        )
        val installIntent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        context.startActivity(installIntent)
        return true
    }

    private fun parseBuildNumber(name: String, body: String): Int {
        val buildRegex = Regex("""#(\d+)""")
        buildRegex.find(name)?.groupValues?.getOrNull(1)?.toIntOrNull()?.let { return it }
        val codeRegex = Regex("""versionCode[:：\s]+(\d+)""", RegexOption.IGNORE_CASE)
        codeRegex.find(body)?.groupValues?.getOrNull(1)?.toIntOrNull()?.let { return it }
        return BuildConfig.VERSION_CODE + 1
    }
}
