package com.agentreact.android.ui.theme

import android.app.Activity
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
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
import androidx.compose.ui.unit.dp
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
    AccentPaletteOption(
        key = "rose",
        label = "绯红",
        previewColor = Color(0xFF9C4057),
        lightPrimary = Color(0xFF9C4057),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFFFFD9DF),
        lightOnPrimaryContainer = Color(0xFF3F0016),
        lightSecondary = Color(0xFF75565C),
        lightSecondaryContainer = Color(0xFFFFD9DF),
        lightOnSecondaryContainer = Color(0xFF2B151A),
        lightTertiary = Color(0xFF7A5732),
        lightTertiaryContainer = Color(0xFFFFDCBC),
        lightOnTertiaryContainer = Color(0xFF2C1700),
        darkPrimary = Color(0xFFFFB1C0),
        darkOnPrimary = Color(0xFF60112A),
        darkPrimaryContainer = Color(0xFF7E2940),
        darkOnPrimaryContainer = Color(0xFFFFD9DF),
        darkSecondary = Color(0xFFE4BDC4),
        darkSecondaryContainer = Color(0xFF5B3F45),
        darkOnSecondaryContainer = Color(0xFFFFD9DF),
        darkTertiary = Color(0xFFECBE91),
        darkTertiaryContainer = Color(0xFF5F401D),
        darkOnTertiaryContainer = Color(0xFFFFDCBC),
    ),
    AccentPaletteOption(
        key = "slate",
        label = "石板",
        previewColor = Color(0xFF3B5A78),
        lightPrimary = Color(0xFF3B5A78),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFFD3E4F8),
        lightOnPrimaryContainer = Color(0xFF0D243A),
        lightSecondary = Color(0xFF51606F),
        lightSecondaryContainer = Color(0xFFD5E4F4),
        lightOnSecondaryContainer = Color(0xFF101D2A),
        lightTertiary = Color(0xFF5E5A78),
        lightTertiaryContainer = Color(0xFFE4DFFF),
        lightOnTertiaryContainer = Color(0xFF1A1632),
        darkPrimary = Color(0xFFA9C7E7),
        darkOnPrimary = Color(0xFF10304B),
        darkPrimaryContainer = Color(0xFF254461),
        darkOnPrimaryContainer = Color(0xFFD3E4F8),
        darkSecondary = Color(0xFFB9C8D8),
        darkSecondaryContainer = Color(0xFF394857),
        darkOnSecondaryContainer = Color(0xFFD5E4F4),
        darkTertiary = Color(0xFFC7C2E4),
        darkTertiaryContainer = Color(0xFF46435F),
        darkOnTertiaryContainer = Color(0xFFE4DFFF),
    ),
)

private val ACCENT_BY_KEY = ACCENT_PALETTE_OPTIONS.associateBy { it.key }

/**
 * Material 3 Expressive 圆角层级，对齐 FlClash 柔和圆润的视觉语言。
 */
private val AppShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(18.dp),
    large = RoundedCornerShape(22.dp),
    extraLarge = RoundedCornerShape(28.dp),
)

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
        letterSpacing = (-0.25).sp,
    ),
    headlineSmall = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 20.sp,
        lineHeight = 28.sp,
        letterSpacing = (-0.15).sp,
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
        lineHeight = 23.5.sp,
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
            background = Color(0xFF0F1218),
            surface = Color(0xFF0F1218),
            surfaceContainerLowest = Color(0xFF0A0D12),
            surfaceContainerLow = Color(0xFF161B23),
            surfaceContainer = Color(0xFF1C222C),
            surfaceContainerHigh = Color(0xFF252C38),
            surfaceContainerHighest = Color(0xFF303846),
            outlineVariant = Color(0xFF394252),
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
            background = Color(0xFFF4F7FB),
            surface = Color(0xFFF4F7FB),
            surfaceContainerLowest = Color(0xFFFFFFFF),
            surfaceContainerLow = Color(0xFFFAFCFF),
            surfaceContainer = Color(0xFFECF1F8),
            surfaceContainerHigh = Color(0xFFE3EAF4),
            surfaceContainerHighest = Color(0xFFD8E1EE),
            outlineVariant = Color(0xFFC7D1E0),
        )
    }
}

/**
 * 原生 Material You 主题系统：
 * - Android 12+ 默认启用系统壁纸动态取色（Dynamic Color）
 * - 完整匹配系统状态栏/导航栏明暗图标反差
 * - 继承系统默认字体族并优化中文排版行高与 FlClash 色阶层次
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
            surfaceContainerLow = Color(0xFF0D1015),
            surfaceContainer = Color(0xFF151921),
            surfaceContainerHigh = Color(0xFF1E232D),
            surfaceContainerHighest = Color(0xFF282E3B),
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
        shapes = AppShapes,
        content = content,
    )
}
