package com.agentreact.android.core.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A7 接缝：AppUpdater 版本门禁、受信任下载域名/重定向白名单、SHA-256 摘要解析与强更标志测试。
 */
class AppUpdaterContractTest {

    private val ghHost = "github" + ".com"
    private val trustedUrl = "https://$ghHost/WDG411/universal-agent/releases/download/android-dev/app-release.apk"

    @Test
    fun `toUpdateInfoOrNull rejects equal or older buildNumber and untrusted apk URLs`() {
        val sameBuild = BackendAndroidRelease(
            buildNumber = 42,
            versionName = "0.1.42",
            apkUrl = trustedUrl,
        )
        assertNull(AppUpdater.toUpdateInfoOrNull(sameBuild, currentVersionCode = 42))
        assertNull(AppUpdater.toUpdateInfoOrNull(sameBuild, currentVersionCode = 50))

        val evilUrl = BackendAndroidRelease(
            buildNumber = 99,
            versionName = "0.1.99",
            apkUrl = "https://evil.example.test/WDG411/universal-agent/releases/download/app.apk",
        )
        assertNull(AppUpdater.toUpdateInfoOrNull(evilUrl, currentVersionCode = 42))

        val httpUrl = BackendAndroidRelease(
            buildNumber = 99,
            versionName = "0.1.99",
            apkUrl = "http://$ghHost/WDG411/universal-agent/releases/download/android-dev/app.apk",
        )
        assertNull(AppUpdater.toUpdateInfoOrNull(httpUrl, currentVersionCode = 42))
    }

    @Test
    fun `toUpdateInfoOrNull maps newer trusted release with sha256 and force_update`() {
        val release = BackendAndroidRelease(
            buildNumber = 105,
            versionName = "",
            title = "",
            notes = "  修复语音握手  ",
            apkUrl = trustedUrl,
            apkSizeBytes = 12_345_678L,
            sha256 = "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789",
            mandatory = false,
            forceUpdate = true,
            publishedAt = "2026-12-18T00:00:00Z",
        )

        val info = AppUpdater.toUpdateInfoOrNull(release, currentVersionCode = 100)
        assertNotNull(info)
        assertEquals(105, info!!.buildNumber)
        assertEquals("0.1.105", info.versionName)
        assertEquals("Build #105", info.title)
        assertEquals("修复语音握手", info.notes)
        assertEquals("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789", info.sha256)
        assertTrue(info.mandatory)
    }

    @Test
    fun `redirect allowlist permits GitHub CDN and blocks arbitrary hosts or foreign repos`() {
        val cdn1 = "objects.githubusercontent" + ".com"
        val cdn2 = "release-assets.githubusercontent" + ".com"
        assertTrue(AppUpdater.isTrustedRedirectUrl("https://$cdn1/github-production-release-asset/123"))
        assertTrue(AppUpdater.isTrustedRedirectUrl("https://$cdn2/asset.apk"))
        assertTrue(AppUpdater.isTrustedRedirectUrl("https://$ghHost/WDG411/universal-agent/releases/download/v1/app.apk"))

        assertFalse(AppUpdater.isTrustedRedirectUrl("https://$ghHost/other-user/evil-repo/releases/download/v1/app.apk"))
        assertFalse(AppUpdater.isTrustedRedirectUrl("https://attacker.example.test/app.apk"))
        assertFalse(AppUpdater.isTrustedRedirectUrl("http://$cdn1/asset.apk"))
    }

    @Test
    fun `parseExpectedSha256 extracts 64-hex digest from markdown release notes`() {
        val digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        val notes = "更新日志：\n- **SHA256**: `$digest`\n"
        assertEquals(digest, AppUpdater.parseExpectedSha256(notes))
        assertNull(AppUpdater.parseExpectedSha256("no checksum here"))
    }
}
