package com.agentreact.android.ui.theme

import android.app.Activity
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import com.agentreact.android.core.network.ThemeMode

data class AccentPaletteOption(
    val key: String,
    val label: String,
    val previewColor: Color,
    val lightPrimary: Color,
    val lightOnPrimary: Color,
    val lightPrimaryContainer: Color,
    val lightOnPrimaryContainer: Color,
    val lightSecondary: Color,
    val lightSecondaryContainer: Color,
    val lightOnSecondaryContainer: Color,
    val lightTertiary: Color,
    val lightTertiaryContainer: Color,
    val lightOnTertiaryContainer: Color,
    val darkPrimary: Color,
    val darkOnPrimary: Color,
    val darkPrimaryContainer: Color,
    val darkOnPrimaryContainer: Color,
    val darkSecondary: Color,
    val darkSecondaryContainer: Color,
    val darkOnSecondaryContainer: Color,
    val darkTertiary: Color,
    val darkTertiaryContainer: Color,
    val darkOnTertiaryContainer: Color,
)

val ACCENT_PALETTE_OPTIONS: List<AccentPaletteOption> = listOf(
    AccentPaletteOption(
        key = "ocean",
        label = "海蓝",
        previewColor = Color(0xFF0061A4),
        lightPrimary = Color(0xFF0061A4),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFFD1E4FF),
        lightOnPrimaryContainer = Color(0xFF001D36),
        lightSecondary = Color(0xFF535F70),
        lightSecondaryContainer = Color(0xFFD7E3F7),
        lightOnSecondaryContainer = Color(0xFF101C2B),
        lightTertiary = Color(0xFF6B5778),
        lightTertiaryContainer = Color(0xFFF2DAFF),
        lightOnTertiaryContainer = Color(0xFF251431),
        darkPrimary = Color(0xFF9ECAFF),
        darkOnPrimary = Color(0xFF003258),
        darkPrimaryContainer = Color(0xFF00497D),
        darkOnPrimaryContainer = Color(0xFFD1E4FF),
        darkSecondary = Color(0xFFBBC7DB),
        darkSecondaryContainer = Color(0xFF3B4858),
        darkOnSecondaryContainer = Color(0xFFD7E3F7),
        darkTertiary = Color(0xFFD6BEE4),
        darkTertiaryContainer = Color(0xFF523F5F),
        darkOnTertiaryContainer = Color(0xFFF2DAFF),
    ),
    AccentPaletteOption(
        key = "emerald",
        label = "翡翠",
        previewColor = Color(0xFF006C4C),
        lightPrimary = Color(0xFF006C4C),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFF89F8C7),
        lightOnPrimaryContainer = Color(0xFF002114),
        lightSecondary = Color(0xFF4D6357),
        lightSecondaryContainer = Color(0xFFCFE9D9),
        lightOnSecondaryContainer = Color(0xFF0A1F16),
        lightTertiary = Color(0xFF3D6373),
        lightTertiaryContainer = Color(0xFFC1E8FB),
        lightOnTertiaryContainer = Color(0xFF001F29),
        darkPrimary = Color(0xFF6CDBAC),
        darkOnPrimary = Color(0xFF003826),
        darkPrimaryContainer = Color(0xFF005138),
        darkOnPrimaryContainer = Color(0xFF89F8C7),
        darkSecondary = Color(0xFFB3CCBE),
        darkSecondaryContainer = Color(0xFF354B40),
        darkOnSecondaryContainer = Color(0xFFCFE9D9),
        darkTertiary = Color(0xFFA5CCDF),
        darkTertiaryContainer = Color(0xFF244C5B),
        darkOnTertiaryContainer = Color(0xFFC1E8FB),
    ),
    AccentPaletteOption(
        key = "violet",
        label = "暮紫",
        previewColor = Color(0xFF6750A4),
        lightPrimary = Color(0xFF6750A4),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFFEADDFF),
        lightOnPrimaryContainer = Color(0xFF21005D),
        lightSecondary = Color(0xFF625B71),
        lightSecondaryContainer = Color(0xFFE8DEF8),
        lightOnSecondaryContainer = Color(0xFF1D192B),
        lightTertiary = Color(0xFF7D5260),
        lightTertiaryContainer = Color(0xFFFFD8E4),
        lightOnTertiaryContainer = Color(0xFF31111D),
        darkPrimary = Color(0xFFD0BCFF),
        darkOnPrimary = Color(0xFF381E72),
        darkPrimaryContainer = Color(0xFF4F378B),
        darkOnPrimaryContainer = Color(0xFFEADDFF),
        darkSecondary = Color(0xFFCCC2DC),
        darkSecondaryContainer = Color(0xFF4A4458),
        darkOnSecondaryContainer = Color(0xFFE8DEF8),
        darkTertiary = Color(0xFFEFB8C8),
        darkTertiaryContainer = Color(0xFF633B48),
        darkOnTertiaryContainer = Color(0xFFFFD8E4),
    ),
    AccentPaletteOption(
        key = "amber",
        label = "琥珀",
        previewColor = Color(0xFF8B5000),
        lightPrimary = Color(0xFF8B5000),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFFFFDCBE),
        lightOnPrimaryContainer = Color(0xFF2C1600),
        lightSecondary = Color(0xFF725A42),
        lightSecondaryContainer = Color(0xFFFEDDBE),
        lightOnSecondaryContainer = Color(0xFF291806),
        lightTertiary = Color(0xFF58633A),
        lightTertiaryContainer = Color(0xFFDCE8B4),
        lightOnTertiaryContainer = Color(0xFF161E01),
        darkPrimary = Color(0xFFFFB870),
        darkOnPrimary = Color(0xFF4A2800),
        darkPrimaryContainer = Color(0xFF693C00),
        darkOnPrimaryContainer = Color(0xFFFFDCBE),
        darkSecondary = Color(0xFFE0C1A3),
        darkSecondaryContainer = Color(0xFF59422C),
        darkOnSecondaryContainer = Color(0xFFFEDDBE),
        darkTertiary = Color(0xFFC0CC9A),
        darkTertiaryContainer = Color(0xFF414B24),
        darkOnTertiaryContainer = Color(0xFFDCE8B4),
    ),
)

private val ACCENT_BY_KEY = ACCENT_PALETTE_OPTIONS.associateBy { it.key }

/**
 * 严格遵循系统默认字体族（FontFamily.Default），自动适配设备系统字体，
 * 并针对中文阅读优化字号层级与行高。
 */
private val SystemAppTypography = Typography(
    headlineMedium = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 24.sp,
        lineHeight = 32.sp,
        letterSpacing = (-0.2).sp,
    ),
    headlineSmall = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 20.sp,
        lineHeight = 28.sp,
    ),
    titleLarge = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 18.sp,
        lineHeight = 26.sp,
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 16.sp,
        lineHeight = 22.sp,
    ),
    titleSmall = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Medium,
        fontSize = 14.5.sp,
        lineHeight = 20.sp,
    ),
    bodyLarge = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 23.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 21.sp,
    ),
    bodySmall = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Normal,
        fontSize = 12.5.sp,
        lineHeight = 18.sp,
    ),
    labelLarge = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Medium,
        fontSize = 13.5.sp,
        lineHeight = 18.sp,
    ),
    labelMedium = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp,
        lineHeight = 16.sp,
    ),
    labelSmall = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 14.sp,
    ),
)

private fun buildFallbackScheme(dark: Boolean, accentKey: String): ColorScheme {
    val palette = ACCENT_BY_KEY[accentKey] ?: ACCENT_PALETTE_OPTIONS.first()
    return if (dark) {
        darkColorScheme(
            primary = palette.darkPrimary,
            onPrimary = palette.darkOnPrimary,
            primaryContainer = palette.darkPrimaryContainer,
            onPrimaryContainer = palette.darkOnPrimaryContainer,
            secondary = palette.darkSecondary,
            secondaryContainer = palette.darkSecondaryContainer,
            onSecondaryContainer = palette.darkOnSecondaryContainer,
            tertiary = palette.darkTertiary,
            tertiaryContainer = palette.darkTertiaryContainer,
            onTertiaryContainer = palette.darkOnTertiaryContainer,
            background = Color(0xFF101318),
            surface = Color(0xFF101318),
            surfaceContainerLowest = Color(0xFF0B0E12),
            surfaceContainerLow = Color(0xFF171B22),
            surfaceContainer = Color(0xFF1D222B),
            surfaceContainerHigh = Color(0xFF272D38),
            surfaceContainerHighest = Color(0xFF323946),
        )
    } else {
        lightColorScheme(
            primary = palette.lightPrimary,
            onPrimary = palette.lightOnPrimary,
            primaryContainer = palette.lightPrimaryContainer,
            onPrimaryContainer = palette.lightOnPrimaryContainer,
            secondary = palette.lightSecondary,
            secondaryContainer = palette.lightSecondaryContainer,
            onSecondaryContainer = palette.lightOnSecondaryContainer,
            tertiary = palette.lightTertiary,
            tertiaryContainer = palette.lightTertiaryContainer,
            onTertiaryContainer = palette.lightOnTertiaryContainer,
            background = Color(0xFFF6F8FC),
            surface = Color(0xFFF6F8FC),
            surfaceContainerLowest = Color(0xFFFFFFFF),
            surfaceContainerLow = Color(0xFFEFF3FA),
            surfaceContainer = Color(0xFFE8EEF7),
            surfaceContainerHigh = Color(0xFFDFE6F2),
            surfaceContainerHighest = Color(0xFFD5DFEE),
        )
    }
}

/**
 * 原生 Material You 主题系统：
 * - Android 12+ 默认启用系统壁纸动态取色（Dynamic Color）
 * - 完整匹配系统状态栏/导航栏明暗图标反差
 * - 继承系统默认字体族并优化中文排版行高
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
    val view = LocalView.current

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
            surfaceContainerHigh = Color(0xFF1E222B),
        )
    }

    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as? Activity)?.window ?: return@SideEffect
            val controller = WindowCompat.getInsetsController(window, view)
            controller.isAppearanceLightStatusBars = !useDark
            controller.isAppearanceLightNavigationBars = !useDark
        }
    }

    MaterialTheme(
        colorScheme = scheme,
        typography = SystemAppTypography,
        content = content,
    )
}
