package com.agentreact.android.core.update

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import com.agentreact.android.BuildConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.TimeUnit

private const val RELEASE_API_URL =
    "https://api.github.com/repos/WDG411/universal-agent/releases/tags/android-dev"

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

    suspend fun checkForUpdate(): Result<UpdateInfo?> = withContext(Dispatchers.IO) {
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

    suspend fun downloadApk(
        info: UpdateInfo,
        onProgress: (progress: Float, downloadedBytes: Long) -> Unit,
    ): Result<File> = withContext(Dispatchers.IO) {
        runCatching {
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
