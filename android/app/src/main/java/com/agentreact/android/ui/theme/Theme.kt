package com.agentreact.android.ui.theme

import android.app.Activity
import android.os.Build
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.FastOutSlowInEasing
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
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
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

/**
 * 全局动效曲线令牌（对齐 Universal Agent 设计系统规格书）。
 */
object AppMotion {
    const val StateChangeMs: Int = 120
    const val SurfaceEnterMs: Int = 240
    const val SurfaceExitMs: Int = 160

    val StateChangeEasing = FastOutSlowInEasing
    val SurfaceEnterEasing = CubicBezierEasing(0.2f, 0f, 0f, 1f)
    val SurfaceExitEasing = CubicBezierEasing(0.3f, 0f, 1f, 1f)
}

/**
 * 等宽技术数据排版令牌（代码块、版本号、通话计时、延迟数值，启用 tabular-nums）。
 */
object AppMonoTypography {
    val monoMedium = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Medium,
        fontSize = 13.sp,
        lineHeight = 18.sp,
        fontFeatureSettings = "tnum",
    )

    val monoSmall = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 16.sp,
        fontFeatureSettings = "tnum",
    )
}

/**
 * 扩展语义色与表面层级令牌（三套主题通用）：
 * - cardSurface: Light 为 surfaceContainerLowest (#FFFFFF)，Dark/AMOLED 为 surfaceContainerLow (#252420 / #141311)
 * - tabIndicatorSurface: Light 为 surfaceContainerLowest (#FFFFFF)，Dark/AMOLED 为 surfaceContainerHigh (#33312C / #252420)
 */
@Immutable
data class SemanticColors(
    val success: Color = Color(0xFF147B3B),
    val onSuccess: Color = Color(0xFFFFFFFF),
    val warning: Color = Color(0xFF9B4708),
    val onWarning: Color = Color(0xFFFFFFFF),
    val cardSurface: Color = Color(0xFFFFFFFF),
    val tabIndicatorSurface: Color = Color(0xFFFFFFFF),
    val isDark: Boolean = false,
    val isAmoled: Boolean = false,
)

val LocalSemanticColors = staticCompositionLocalOf { SemanticColors() }

/**
 * 全局快捷明暗主题切换回调（由 AppShell 注入，供各页面顶部栏 ThemeToggleButton 调用）。
 */
val LocalOnToggleTheme = staticCompositionLocalOf<() -> Unit> { {} }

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
        key = "terracotta",
        label = "赤陶",
        previewColor = Color(0xFFA8482A),
        lightPrimary = Color(0xFFA8482A),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFF8E391F),
        lightOnPrimaryContainer = Color(0xFFFFEDE8),
        lightSecondary = Color(0xFF5E5B55),
        lightSecondaryContainer = Color(0xFFF0EEE6),
        lightOnSecondaryContainer = Color(0xFF1F1E1D),
        lightTertiary = Color(0xFF78746D),
        lightTertiaryContainer = Color(0xFFE8E5DC),
        lightOnTertiaryContainer = Color(0xFF1F1E1D),
        darkPrimary = Color(0xFFE27D5E),
        darkOnPrimary = Color(0xFF260E06),
        darkPrimaryContainer = Color(0xFFA8482A),
        darkOnPrimaryContainer = Color(0xFFFFEDE8),
        darkSecondary = Color(0xFFB5B0A6),
        darkSecondaryContainer = Color(0xFF2F2D28),
        darkOnSecondaryContainer = Color(0xFFECE8DF),
        darkTertiary = Color(0xFF8E8980),
        darkTertiaryContainer = Color(0xFF33312C),
        darkOnTertiaryContainer = Color(0xFFECE8DF),
    ),
    AccentPaletteOption(
        key = "ocean",
        label = "海蓝",
        previewColor = Color(0xFF0061A4),
        lightPrimary = Color(0xFF0061A4),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFFD1E4FF),
        lightOnPrimaryContainer = Color(0xFF001D36),
        lightSecondary = Color(0xFF535F70),
        lightSecondaryContainer = Color(0xFFF0EEE6),
        lightOnSecondaryContainer = Color(0xFF1F1E1D),
        lightTertiary = Color(0xFF6B5778),
        lightTertiaryContainer = Color(0xFFE8E5DC),
        lightOnTertiaryContainer = Color(0xFF1F1E1D),
        darkPrimary = Color(0xFF9ECAFF),
        darkOnPrimary = Color(0xFF003258),
        darkPrimaryContainer = Color(0xFF00497D),
        darkOnPrimaryContainer = Color(0xFFD1E4FF),
        darkSecondary = Color(0xFFBBC7DB),
        darkSecondaryContainer = Color(0xFF2F2D28),
        darkOnSecondaryContainer = Color(0xFFECE8DF),
        darkTertiary = Color(0xFFD6BEE4),
        darkTertiaryContainer = Color(0xFF33312C),
        darkOnTertiaryContainer = Color(0xFFECE8DF),
    ),
    AccentPaletteOption(
        key = "emerald",
        label = "翡翠",
        previewColor = Color(0xFF147B3B),
        lightPrimary = Color(0xFF147B3B),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFF0F602D),
        lightOnPrimaryContainer = Color(0xFFE6F8EC),
        lightSecondary = Color(0xFF4D6357),
        lightSecondaryContainer = Color(0xFFF0EEE6),
        lightOnSecondaryContainer = Color(0xFF1F1E1D),
        lightTertiary = Color(0xFF3D6373),
        lightTertiaryContainer = Color(0xFFE8E5DC),
        lightOnTertiaryContainer = Color(0xFF1F1E1D),
        darkPrimary = Color(0xFF6CDBAC),
        darkOnPrimary = Color(0xFF003826),
        darkPrimaryContainer = Color(0xFF005138),
        darkOnPrimaryContainer = Color(0xFF89F8C7),
        darkSecondary = Color(0xFFB3CCBE),
        darkSecondaryContainer = Color(0xFF2F2D28),
        darkOnSecondaryContainer = Color(0xFFECE8DF),
        darkTertiary = Color(0xFFA5CCDF),
        darkTertiaryContainer = Color(0xFF33312C),
        darkOnTertiaryContainer = Color(0xFFECE8DF),
    ),
    AccentPaletteOption(
        key = "amber",
        label = "琥珀",
        previewColor = Color(0xFF9B4708),
        lightPrimary = Color(0xFF9B4708),
        lightOnPrimary = Color(0xFFFFFFFF),
        lightPrimaryContainer = Color(0xFF7D3704),
        lightOnPrimaryContainer = Color(0xFFFFEFE0),
        lightSecondary = Color(0xFF725A42),
        lightSecondaryContainer = Color(0xFFF0EEE6),
        lightOnSecondaryContainer = Color(0xFF1F1E1D),
        lightTertiary = Color(0xFF58633A),
        lightTertiaryContainer = Color(0xFFE8E5DC),
        lightOnTertiaryContainer = Color(0xFF1F1E1D),
        darkPrimary = Color(0xFFFFB870),
        darkOnPrimary = Color(0xFF4A2800),
        darkPrimaryContainer = Color(0xFF693C00),
        darkOnPrimaryContainer = Color(0xFFFFDCBE),
        darkSecondary = Color(0xFFE0C1A3),
        darkSecondaryContainer = Color(0xFF2F2D28),
        darkOnSecondaryContainer = Color(0xFFECE8DF),
        darkTertiary = Color(0xFFC0CC9A),
        darkTertiaryContainer = Color(0xFF33312C),
        darkOnTertiaryContainer = Color(0xFFECE8DF),
    ),
)

private val ACCENT_BY_KEY = ACCENT_PALETTE_OPTIONS.associateBy { it.key }

/**
 * 大圆角体系：sm=8dp, default=12dp, md=16dp, lg=20dp, xl=28dp。
 */
private val AppShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(20.dp),
    extraLarge = RoundedCornerShape(28.dp),
)

/**
 * 暖羊皮纸编辑衬线 + 无衬线排版体系：
 * - displayLarge / headlineLarge / headlineMedium 使用衬线族（FontFamily.Serif）
 * - 正文与控件使用系统无衬线族，针对中文与移动阅读优化行高与字重
 */
private val EditorialAppTypography = Typography(
    displayLarge = TextStyle(
        fontFamily = FontFamily.Serif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 28.sp,
        lineHeight = 34.sp,
        letterSpacing = (-0.25).sp,
    ),
    headlineLarge = TextStyle(
        fontFamily = FontFamily.Serif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 24.sp,
        lineHeight = 30.sp,
        letterSpacing = (-0.2).sp,
    ),
    headlineMedium = TextStyle(
        fontFamily = FontFamily.Serif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 20.sp,
        lineHeight = 26.sp,
        letterSpacing = (-0.1).sp,
    ),
    headlineSmall = TextStyle(
        fontFamily = FontFamily.Serif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 18.sp,
        lineHeight = 24.sp,
        letterSpacing = (-0.1).sp,
    ),
    titleLarge = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 18.sp,
        lineHeight = 24.sp,
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 16.sp,
        lineHeight = 22.sp,
    ),
    titleSmall = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    bodyLarge = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 24.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    bodySmall = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.Normal,
        fontSize = 12.sp,
        lineHeight = 18.sp,
    ),
    labelLarge = TextStyle(
        fontFamily = FontFamily.Default,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp,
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

private fun buildParchmentScheme(dark: Boolean, accentKey: String): ColorScheme {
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
            background = Color(0xFF1B1A17),
            onBackground = Color(0xFFECE8DF),
            surface = Color(0xFF1B1A17),
            onSurface = Color(0xFFECE8DF),
            surfaceVariant = Color(0xFF2B2A25),
            onSurfaceVariant = Color(0xFFB5B0A6),
            surfaceDim = Color(0xFF141311),
            surfaceContainerLowest = Color(0xFF141311),
            surfaceContainerLow = Color(0xFF252420),
            surfaceContainer = Color(0xFF2B2A25),
            surfaceContainerHigh = Color(0xFF33312C),
            surfaceContainerHighest = Color(0xFF3D3B35),
            outline = Color(0xFF8E8980),
            outlineVariant = Color(0xFF3A3832),
            error = Color(0xFFFFB4AB),
            onError = Color(0xFF690005),
            errorContainer = Color(0xFF93000A),
            onErrorContainer = Color(0xFFFFDAD6),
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
            background = Color(0xFFFAF9F5),
            onBackground = Color(0xFF1F1E1D),
            surface = Color(0xFFFAF9F5),
            onSurface = Color(0xFF1F1E1D),
            surfaceVariant = Color(0xFFF0EEE6),
            onSurfaceVariant = Color(0xFF5E5B55),
            surfaceDim = Color(0xFFE6E3D8),
            surfaceContainerLowest = Color(0xFFFFFFFF),
            surfaceContainerLow = Color(0xFFF5F3EC),
            surfaceContainer = Color(0xFFF0EEE6),
            surfaceContainerHigh = Color(0xFFE8E5DC),
            surfaceContainerHighest = Color(0xFFDFDCD2),
            outline = Color(0xFF78746D),
            outlineVariant = Color(0xFFDCD8CC),
            error = Color(0xFFBA1A1A),
            onError = Color(0xFFFFFFFF),
            errorContainer = Color(0xFFFFDAD6),
            onErrorContainer = Color(0xFF410002),
        )
    }
}

/**
 * Universal Agent 暖羊皮纸极简 Material 3 主题系统：
 * - 完整支持 Light（暖羊皮纸）/ Dark（深炭灰）/ AMOLED（纯黑省电）三套主题无缝切换
 * - 通过 LocalSemanticColors 向全应用提供 cardSurface / tabIndicatorSurface / success / warning 令牌
 */
@Composable
fun AgentVoiceTheme(
    themeMode: ThemeMode = ThemeMode.SYSTEM,
    dynamicColor: Boolean = false,
    amoledPureBlack: Boolean = false,
    accentKey: String = "terracotta",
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
        else -> buildParchmentScheme(useDark, accentKey)
    }

    val effectiveAmoled = useDark && amoledPureBlack
    if (effectiveAmoled) {
        scheme = scheme.copy(
            background = Color(0xFF000000),
            surface = Color(0xFF000000),
            surfaceDim = Color(0xFF000000),
            surfaceContainerLowest = Color(0xFF0A0A09),
            surfaceContainerLow = Color(0xFF141311),
            surfaceContainer = Color(0xFF1B1A17),
            surfaceContainerHigh = Color(0xFF252420),
            surfaceContainerHighest = Color(0xFF2F2D28),
            outlineVariant = Color(0xFF2B2A25),
        )
    }

    val semanticColors = SemanticColors(
        success = Color(0xFF147B3B),
        onSuccess = Color(0xFFFFFFFF),
        warning = Color(0xFF9B4708),
        onWarning = Color(0xFFFFFFFF),
        cardSurface = if (useDark) scheme.surfaceContainerLow else scheme.surfaceContainerLowest,
        tabIndicatorSurface = if (useDark) scheme.surfaceContainerHigh else scheme.surfaceContainerLowest,
        isDark = useDark,
        isAmoled = effectiveAmoled,
    )

    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as? Activity)?.window ?: return@SideEffect
            val controller = WindowCompat.getInsetsController(window, view)
            controller.isAppearanceLightStatusBars = !useDark
            controller.isAppearanceLightNavigationBars = !useDark
        }
    }

    CompositionLocalProvider(LocalSemanticColors provides semanticColors) {
        MaterialTheme(
            colorScheme = scheme,
            typography = EditorialAppTypography,
            shapes = AppShapes,
            content = content,
        )
    }
}
