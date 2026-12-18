@file:OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)

package com.agentreact.android.core.update

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.SseStreamClient
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNames
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Call
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.TimeUnit

private const val RELEASE_API_URL =
    "https://api.github.com/repos/WDG411/universal-agent/releases/tags/android-dev"
private const val EXPECTED_GITHUB_REPO_PREFIX = "/WDG411/universal-agent/"
private const val EXPECTED_GITHUB_DOWNLOAD_PREFIX = "/WDG411/universal-agent/releases/download/"
private const val UPDATE_NOTIFICATION_CHANNEL_ID = "app_updates"
private const val UPDATE_NOTIFICATION_ID = 4102
private const val MAX_DOWNLOAD_REDIRECTS = 5
private val ALLOWED_REDIRECT_HOSTS = setOf(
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
internal data class BackendAndroidRelease(
    @SerialName("version_code")
    @JsonNames("build_number", "version_code")
    val buildNumber: Int = 0,
    @SerialName("version")
    @JsonNames("version_name", "version")
    val versionName: String = "",
    val title: String = "",
    @SerialName("release_notes")
    @JsonNames("notes", "release_notes")
    val notes: String = "",
    @SerialName("download_url")
    @JsonNames("apk_url", "download_url")
    val apkUrl: String = "",
    @SerialName("apk_size_bytes") val apkSizeBytes: Long = 0L,
    @SerialName("sha256")
    @JsonNames("sha", "sha256")
    val sha256: String = "",
    val mandatory: Boolean = false,
    @SerialName("force_update") val forceUpdate: Boolean = false,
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
    val sha256: String = "",
    val mandatory: Boolean = false,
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

interface AppUpdateGateway {
    suspend fun checkForUpdate(transport: AuthorizedHttpTransport? = null): Result<UpdateInfo?>
    fun subscribeReleaseEvents(
        transport: AuthorizedHttpTransport,
        sseClient: SseStreamClient,
    ): Flow<UpdateInfo>
    suspend fun downloadApk(
        info: UpdateInfo,
        onProgress: (progress: Float, downloadedBytes: Long) -> Unit,
    ): Result<File>
    fun showUpdateReadyNotification(info: UpdateInfo, apkFile: File)
    fun installApk(apkFile: File): Boolean
}

class AppUpdater(private val context: Context) : AppUpdateGateway {

    companion object {
        private val SHA256_REGEX = Regex("""sha256\*{0,2}[:：\s`]+([0-9a-fA-F]{64})""", RegexOption.IGNORE_CASE)
        private val BUILD_NUMBER_REGEX = Regex("""#(\d+)""")
        private val VERSION_CODE_REGEX = Regex("""versionCode[:：\s]+(\d+)""", RegexOption.IGNORE_CASE)

        internal fun isTrustedInitialApkUrl(url: String): Boolean {
            val parsed = url.trim().toHttpUrlOrNull() ?: return false
            return parsed.scheme == "https" &&
                parsed.host.equals("github.com", ignoreCase = true) &&
                parsed.encodedPath.startsWith(EXPECTED_GITHUB_DOWNLOAD_PREFIX)
        }

        internal fun isTrustedRedirectUrl(url: String): Boolean {
            val parsed = url.trim().toHttpUrlOrNull() ?: return false
            if (parsed.scheme != "https") return false
            val host = parsed.host.lowercase()
            if (host !in ALLOWED_REDIRECT_HOSTS) return false
            if (host == "github.com" && !parsed.encodedPath.startsWith(EXPECTED_GITHUB_REPO_PREFIX)) {
                return false
            }
            return true
        }

        internal fun parseExpectedSha256(notes: String): String? =
            SHA256_REGEX.find(notes)?.groupValues?.getOrNull(1)?.lowercase()

        internal fun toUpdateInfoOrNull(
            release: BackendAndroidRelease,
            currentVersionCode: Int = BuildConfig.VERSION_CODE,
        ): UpdateInfo? {
            if (release.buildNumber <= currentVersionCode || !isTrustedInitialApkUrl(release.apkUrl)) return null
            return UpdateInfo(
                buildNumber = release.buildNumber,
                versionName = release.versionName.ifBlank { "0.1.${release.buildNumber}" },
                title = release.title.ifBlank { "Build #${release.buildNumber}" },
                notes = release.notes.trim(),
                apkUrl = release.apkUrl,
                apkSizeBytes = release.apkSizeBytes,
                publishedAt = release.publishedAt,
                sha256 = release.sha256.trim().lowercase(),
                mandatory = release.mandatory || release.forceUpdate,
            )
        }
    }

    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
        coerceInputValues = true
    }
    private val apiCheckClient = OkHttpClient.Builder()
        .connectTimeout(20, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()

    // APK 下载禁用自动重定向，改为逐跳白名单复验（兼容 GitHub CDN 302 跳转）。
    private val downloadClient = OkHttpClient.Builder()
        .connectTimeout(20, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .followRedirects(false)
        .followSslRedirects(false)
        .build()

    private inline fun <T> runCatchingCancellable(block: () -> T): Result<T> =
        try {
            Result.success(block())
        } catch (err: CancellationException) {
            throw err
        } catch (err: Throwable) {
            Result.failure(err)
        }

    private fun isTrustedInitialApkUrl(url: String): Boolean {
        val parsed = url.trim().toHttpUrlOrNull() ?: return false
        return parsed.scheme == "https" &&
            parsed.host.equals("github.com", ignoreCase = true) &&
            parsed.encodedPath.startsWith(EXPECTED_GITHUB_DOWNLOAD_PREFIX)
    }

    private fun isTrustedRedirectUrl(url: String): Boolean {
        val parsed = url.trim().toHttpUrlOrNull() ?: return false
        if (parsed.scheme != "https") return false
        val host = parsed.host.lowercase()
        if (host !in ALLOWED_REDIRECT_HOSTS) return false
        if (host == "github.com" && !parsed.encodedPath.startsWith(EXPECTED_GITHUB_REPO_PREFIX)) {
            return false
        }
        return true
    }

    private suspend fun executeWithValidatedRedirects(
        initialUrl: String,
        activeCallRef: AtomicReference<Call?>,
    ): Response {
        require(isTrustedInitialApkUrl(initialUrl)) { "不受信任的 APK 下载地址" }
        var currentUrl = initialUrl
        repeat(MAX_DOWNLOAD_REDIRECTS + 1) { hop ->
            currentCoroutineContext().ensureActive()
            val request = Request.Builder()
                .url(currentUrl)
                .header("User-Agent", "UniversalAgent-Android/${BuildConfig.VERSION_NAME}")
                .build()
            val call = downloadClient.newCall(request)
            activeCallRef.set(call)
            val response = call.execute()
            if (response.code in setOf(301, 302, 303, 307, 308)) {
                val location = response.header("Location")
                response.close()
                if (location.isNullOrBlank() || hop >= MAX_DOWNLOAD_REDIRECTS) {
                    error("APK 下载重定向异常")
                }
                val base = currentUrl.toHttpUrlOrNull() ?: error("APK 下载地址无效")
                val resolved = base.resolve(location)?.toString() ?: error("APK 重定向目标无效")
                require(isTrustedRedirectUrl(resolved)) { "拦截到不受信任的重定向地址" }
                currentUrl = resolved
            } else {
                return response
            }
        }
        error("APK 下载重定向次数超限")
    }

    private fun parseExpectedSha256(notes: String): String? =
        SHA256_REGEX.find(notes)?.groupValues?.getOrNull(1)?.lowercase()

    @Suppress("DEPRECATION")
    private fun extractSigningDigests(pkgInfo: PackageInfo): Set<String> {
        val signatures = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            val signingInfo = pkgInfo.signingInfo ?: return emptySet()
            if (signingInfo.hasMultipleSigners()) {
                signingInfo.apkContentsSigners
            } else {
                signingInfo.signingCertificateHistory
            }
        } else {
            pkgInfo.signatures
        } ?: return emptySet()

        return signatures.map { sig ->
            MessageDigest.getInstance("SHA-256")
                .digest(sig.toByteArray())
                .joinToString("") { b -> "%02x".format(b) }
        }.toSet()
    }

    @Suppress("DEPRECATION")
    private fun verifyDownloadedApkSignature(apkFile: File) {
        val pm = context.packageManager
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            PackageManager.GET_SIGNING_CERTIFICATES
        } else {
            PackageManager.GET_SIGNATURES
        }
        val installedInfo = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageInfo(context.packageName, PackageManager.PackageInfoFlags.of(flags.toLong()))
        } else {
            pm.getPackageInfo(context.packageName, flags)
        }
        val archiveInfo = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.getPackageArchiveInfo(apkFile.absolutePath, PackageManager.PackageInfoFlags.of(flags.toLong()))
        } else {
            pm.getPackageArchiveInfo(apkFile.absolutePath, flags)
        } ?: error("下载的 APK 文件损坏或无法解析签名")

        if (archiveInfo.packageName != context.packageName) {
            error("下载的 APK 包名不匹配（${archiveInfo.packageName}）")
        }
        val installedDigests = extractSigningDigests(installedInfo)
        val archiveDigests = extractSigningDigests(archiveInfo)
        if (installedDigests.isEmpty() || archiveDigests.isEmpty() || installedDigests != archiveDigests) {
            error("下载的 APK 签名与当前应用不一致，已拒绝安装")
        }
    }

    internal fun BackendAndroidRelease.toUpdateInfoOrNull(currentVersionCode: Int = BuildConfig.VERSION_CODE): UpdateInfo? {
        if (buildNumber <= currentVersionCode || !isTrustedInitialApkUrl(apkUrl)) return null
        return UpdateInfo(
            buildNumber = buildNumber,
            versionName = versionName.ifBlank { "0.1.$buildNumber" },
            title = title.ifBlank { "Build #$buildNumber" },
            notes = notes.trim(),
            apkUrl = apkUrl,
            apkSizeBytes = apkSizeBytes,
            publishedAt = publishedAt,
            sha256 = sha256.trim().lowercase(),
            mandatory = mandatory || forceUpdate,
        )
    }

    private sealed interface BackendCheckOutcome {
        data class UpdateAvailable(val info: UpdateInfo) : BackendCheckOutcome
        data object AlreadyUpToDate : BackendCheckOutcome
        data object Unavailable : BackendCheckOutcome
    }

    /**
     * 优先查询后端 Webhook 缓存的最新版本：
     * - 后端返回有效版本且当前已是最新时，直接返回 `Result.success(null)`，绝不回落 GitHub 匿名 API 触发限流 403；
     * - 仅在后端未缓存或网络不可达时回退到 GitHub Releases API。
     */
    override suspend fun checkForUpdate(transport: AuthorizedHttpTransport?): Result<UpdateInfo?> =
        withContext(Dispatchers.IO) {
            if (transport != null) {
                val outcome = runCatchingCancellable {
                    transport.executeAuthorized {
                        transport.buildAuthorizedGetRequest("/updates/android/latest?current_version_code=${BuildConfig.VERSION_CODE}")
                    }.use { resp ->
                        if (!resp.isSuccessful) return@use BackendCheckOutcome.Unavailable
                        val raw = resp.body?.string()?.trim().orEmpty()
                        if (raw.isBlank() || raw == "null") return@use BackendCheckOutcome.Unavailable
                        val release = json.decodeFromString(BackendAndroidRelease.serializer(), raw)
                        if (release.buildNumber <= 0) return@use BackendCheckOutcome.Unavailable
                        if (release.buildNumber <= BuildConfig.VERSION_CODE) {
                            return@use BackendCheckOutcome.AlreadyUpToDate
                        }
                        val info = release.toUpdateInfoOrNull()
                        if (info != null) {
                            BackendCheckOutcome.UpdateAvailable(info)
                        } else {
                            BackendCheckOutcome.Unavailable
                        }
                    }
                }.getOrDefault(BackendCheckOutcome.Unavailable)

                when (outcome) {
                    is BackendCheckOutcome.UpdateAvailable -> return@withContext Result.success(outcome.info)
                    BackendCheckOutcome.AlreadyUpToDate -> return@withContext Result.success(null)
                    BackendCheckOutcome.Unavailable -> Unit
                }
            }
            checkGitHubRelease()
        }

    private suspend fun checkGitHubRelease(): Result<UpdateInfo?> = withContext(Dispatchers.IO) {
        runCatchingCancellable {
            val request = Request.Builder()
                .url(RELEASE_API_URL)
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "UniversalAgent-Android/${BuildConfig.VERSION_NAME}")
                .build()

            apiCheckClient.newCall(request).execute().use { response ->
                if (!response.isSuccessful) {
                    error("检查更新失败（HTTP ${response.code}）")
                }
                val body = response.body?.string().orEmpty()
                val release = json.decodeFromString(GitHubReleaseResponse.serializer(), body)
                val apkAsset = release.assets.firstOrNull { it.name.endsWith(".apk", ignoreCase = true) }
                    ?: error("Release 中未找到 APK 附件")
                if (!isTrustedInitialApkUrl(apkAsset.downloadUrl)) {
                    error("Release APK 地址不在受信任仓库路径内")
                }

                val remoteBuild = parseBuildNumber(release.name, release.body)
                if (remoteBuild <= BuildConfig.VERSION_CODE) {
                    return@runCatchingCancellable null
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
     * 复用统一 [SseStreamClient] 订阅后端 `/api/app/android-release/events` SSE 长连接，
     * GitHub Actions 构建完成后秒级收到新版本通知。
     */
    override fun subscribeReleaseEvents(
        transport: AuthorizedHttpTransport,
        sseClient: SseStreamClient,
    ): Flow<UpdateInfo> = sseClient.subscribeWithBackoff(
        initialBackoffMs = 3_000L,
        maxBackoffMs = 30_000L,
        buildRequest = {
            transport.buildAuthorizedGetRequest(
                path = "/streams/updates",
                accept = "text/event-stream",
            )
        },
    ).mapNotNull { frame ->
        if ((frame.event != "android_release" && frame.event != "release") || frame.data.isBlank()) return@mapNotNull null
        runCatchingCancellable {
            json.decodeFromString(BackendAndroidRelease.serializer(), frame.data).toUpdateInfoOrNull()
        }.getOrNull()
    }

    override suspend fun downloadApk(
        info: UpdateInfo,
        onProgress: (progress: Float, downloadedBytes: Long) -> Unit,
    ): Result<File> = withContext(Dispatchers.IO) {
        runCatchingCancellable {
            val updatesDir = File(context.cacheDir, "updates").apply { mkdirs() }
            val tempFile = File(updatesDir, "universal-agent-android-dev.apk.part")
            val targetFile = File(updatesDir, "universal-agent-android-dev.apk")
            if (tempFile.exists()) tempFile.delete()

            val digest = MessageDigest.getInstance("SHA-256")
            val activeCallRef = AtomicReference<Call?>(null)
            val cancelHandle = currentCoroutineContext()[Job]?.invokeOnCompletion { cause ->
                if (cause != null) {
                    activeCallRef.get()?.cancel()
                }
            }
            try {
                executeWithValidatedRedirects(info.apkUrl, activeCallRef).use { response ->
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
                                currentCoroutineContext().ensureActive()
                                val read = input.read(buffer)
                                if (read == -1) break
                                output.write(buffer, 0, read)
                                digest.update(buffer, 0, read)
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

                val expectedSha256 = info.sha256.takeIf { it.length == 64 } ?: parseExpectedSha256(info.notes)
                if (expectedSha256 != null) {
                    val actualSha256 = digest.digest().joinToString("") { b -> "%02x".format(b) }
                    if (!actualSha256.equals(expectedSha256, ignoreCase = true)) {
                        error("APK SHA-256 校验失败，已中止安装")
                    }
                }

                verifyDownloadedApkSignature(tempFile)

                if (targetFile.exists()) targetFile.delete()
                if (!tempFile.renameTo(targetFile)) {
                    tempFile.copyTo(targetFile, overwrite = true)
                    tempFile.delete()
                }
                targetFile
            } catch (t: Throwable) {
                tempFile.delete()
                throw t
            } finally {
                cancelHandle?.dispose()
                activeCallRef.set(null)
            }
        }
    }

    /**
     * 发送系统通知栏提醒，点击通知直接拉起系统安装器安装已下载好的 APK。
     */
    override fun showUpdateReadyNotification(info: UpdateInfo, apkFile: File) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) return
        }
        val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        val channel = NotificationChannel(
            UPDATE_NOTIFICATION_CHANNEL_ID,
            "应用更新",
            NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = "新版本构建完成并自动下载后提醒安装"
        }
        manager.createNotificationChannel(channel)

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
    override fun installApk(apkFile: File): Boolean {
        if (!context.packageManager.canRequestPackageInstalls()) {
            val settingsIntent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:${context.packageName}"),
            ).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            runCatching { context.startActivity(settingsIntent) }
            return false
        }

        return runCatching {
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
            true
        }.getOrDefault(false)
    }

    private fun parseBuildNumber(name: String, body: String): Int {
        BUILD_NUMBER_REGEX.find(name)?.groupValues?.getOrNull(1)?.toIntOrNull()?.let { return it }
        VERSION_CODE_REGEX.find(body)?.groupValues?.getOrNull(1)?.toIntOrNull()?.let { return it }
        return 0
    }
}
