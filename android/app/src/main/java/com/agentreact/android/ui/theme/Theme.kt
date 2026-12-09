package com.agentreact.android.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import com.agentreact.android.core.network.ThemeMode

private data class AccentPalette(
    val lightPrimary: Color,
    val lightSecondary: Color,
    val darkPrimary: Color,
    val darkSecondary: Color,
)

private val ACCENT_PALETTES = mapOf(
    "ocean" to AccentPalette(
        lightPrimary = Color(0xFF0061A4),
        lightSecondary = Color(0xFF535F70),
        darkPrimary = Color(0xFF9ECAFF),
        darkSecondary = Color(0xFFBBC7DB),
    ),
    "emerald" to AccentPalette(
        lightPrimary = Color(0xFF006C4C),
        lightSecondary = Color(0xFF4D6357),
        darkPrimary = Color(0xFF6CDBAC),
        darkSecondary = Color(0xFFB3CCBE),
    ),
    "violet" to AccentPalette(
        lightPrimary = Color(0xFF6750A4),
        lightSecondary = Color(0xFF625B71),
        darkPrimary = Color(0xFFD0BCFF),
        darkSecondary = Color(0xFFCCC2DC),
    ),
    "amber" to AccentPalette(
        lightPrimary = Color(0xFF8B5000),
        lightSecondary = Color(0xFF725A42),
        darkPrimary = Color(0xFFFFB870),
        darkSecondary = Color(0xFFE0C1A3),
    ),
)

private fun buildFallbackScheme(dark: Boolean, accentKey: String): ColorScheme {
    val palette = ACCENT_PALETTES[accentKey] ?: ACCENT_PALETTES.getValue("ocean")
    return if (dark) {
        darkColorScheme(
            primary = palette.darkPrimary,
            secondary = palette.darkSecondary,
            background = Color(0xFF101318),
            surface = Color(0xFF101318),
            surfaceContainerLowest = Color(0xFF0B0E12),
            surfaceContainerLow = Color(0xFF171B22),
            surfaceContainer = Color(0xFF1D222B),
            surfaceContainerHigh = Color(0xFF272D38),
        )
    } else {
        lightColorScheme(
            primary = palette.lightPrimary,
            secondary = palette.lightSecondary,
            background = Color(0xFFF6F8FC),
            surface = Color(0xFFF6F8FC),
            surfaceContainerLowest = Color(0xFFFFFFFF),
            surfaceContainerLow = Color(0xFFEFF3FA),
            surfaceContainer = Color(0xFFE8EEF7),
            surfaceContainerHigh = Color(0xFFDFE6F2),
        )
    }
}

/**
 * 仿 FlClash Material You 主题系统：
 * - Android 12+ 默认启用壁纸动态取色（Dynamic Color）
 * - 支持多套预设柔和主题色、深浅色与纯黑 OLED 模式
 * - 强调 surfaceContainer 色阶层级，弱化生硬细边框
 */
@Composable
fun AgentVoiceTheme(
    themeMode: ThemeMode = ThemeMode.SYSTEM,
    dynamicColor: Boolean = true,
    amoledPureBlack: Boolean = false,
    accentKey: String = "ocean",
    content: @Composable () -> Unit,
) {
    val systemDark = isSystemInDarkTheme()
    val useDark = when (themeMode) {
        ThemeMode.SYSTEM -> systemDark
        ThemeMode.LIGHT -> false
        ThemeMode.DARK -> true
    }

    val context = LocalContext.current
    var scheme = when {
        dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> {
            if (useDark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        }
        else -> buildFallbackScheme(useDark, accentKey)
    }

    if (useDark && amoledPureBlack) {
        scheme = scheme.copy(
            background = Color.Black,
            surface = Color.Black,
            surfaceContainerLowest = Color.Black,
            surfaceContainerLow = Color(0xFF0E1014),
            surfaceContainer = Color(0xFF161920),
        )
    }

    MaterialTheme(
        colorScheme = scheme,
        content = content,
    )
}
