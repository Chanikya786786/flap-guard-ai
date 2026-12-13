package com.flapguard.v2.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color

val ClinicalBlue = Color(0xFF005FCC)
val ClinicalBlueDark = Color(0xFF3B9EFF)
val ClinicalRed = Color(0xFFC81E1E)
val ClinicalAmber = Color(0xFF9A3412)
val ClinicalGreen = Color(0xFF166534)

@Immutable
data class FlapGuardSemanticColors(
    val red: Color,
    val amber: Color,
    val green: Color,
)

private val DaylightSemanticColors = FlapGuardSemanticColors(
    red = Color(0xFFC81E1E),
    amber = Color(0xFF9A3412),
    green = Color(0xFF166534),
)

private val NightSemanticColors = FlapGuardSemanticColors(
    red = Color(0xFFF87171),
    amber = Color(0xFFFBBF24),
    green = Color(0xFF4ADE80),
)

val LocalFlapGuardColors = staticCompositionLocalOf { DaylightSemanticColors }

@Composable
fun clinicalRed(): Color = LocalFlapGuardColors.current.red

@Composable
fun clinicalAmber(): Color = LocalFlapGuardColors.current.amber

@Composable
fun clinicalGreen(): Color = LocalFlapGuardColors.current.green

private val DaylightScheme = lightColorScheme(
    primary = ClinicalBlue,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFE0F0FF),
    onPrimaryContainer = Color(0xFF004999),
    secondary = Color(0xFF334155),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFE6F2FF),
    onSecondaryContainer = Color(0xFF0055B3),
    tertiary = Color(0xFF0284C7),
    onTertiary = Color.White,
    tertiaryContainer = Color(0xFFE0F2FE),
    onTertiaryContainer = Color(0xFF075985),
    background = Color(0xFFF5F6F8),
    onBackground = Color(0xFF111827),
    surface = Color.White,
    onSurface = Color(0xFF111827),
    surfaceVariant = Color(0xFFEEF0F4),
    onSurfaceVariant = Color(0xFF4B5563),
    surfaceTint = Color.Transparent,
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color.White,
    surfaceContainer = Color.White,
    surfaceContainerHigh = Color.White,
    surfaceContainerHighest = Color(0xFFE2E6EE),
    outline = Color(0xFF64748B),
    outlineVariant = Color(0xFFCBD5E1),
    error = ClinicalRed,
)

private val IcuOledNightScheme = darkColorScheme(
    primary = ClinicalBlueDark,
    onPrimary = Color.Black,
    primaryContainer = Color(0xFF102A46),
    onPrimaryContainer = Color(0xFF90C8FF),
    secondary = Color(0xFF94A3B8),
    onSecondary = Color.Black,
    secondaryContainer = Color(0xFF132C47),
    onSecondaryContainer = Color(0xFF8CC5FF),
    tertiary = Color(0xFF38BDF8),
    onTertiary = Color.Black,
    tertiaryContainer = Color(0xFF0C2D42),
    onTertiaryContainer = Color(0xFFBAE6FD),
    background = Color.Black,
    onBackground = Color(0xFFF3F4F6),
    surface = Color(0xFF121418),
    onSurface = Color(0xFFF3F4F6),
    surfaceVariant = Color(0xFF1C2026),
    onSurfaceVariant = Color(0xFF98A2B3),
    outline = Color(0xFF6B778C),
    outlineVariant = Color(0xFF647084),
    surfaceTint = Color.Transparent,
    surfaceContainerLowest = Color(0xFF121418),
    surfaceContainerLow = Color(0xFF121418),
    surfaceContainer = Color(0xFF121418),
    surfaceContainerHigh = Color(0xFF1C2026),
    surfaceContainerHighest = Color(0xFF252A33),
    error = Color(0xFFF87171),
)

@Composable
fun FlapGuardTheme(darkTheme: Boolean, content: @Composable () -> Unit) {
    val semantics = if (darkTheme) NightSemanticColors else DaylightSemanticColors
    CompositionLocalProvider(LocalFlapGuardColors provides semantics) {
        MaterialTheme(
            colorScheme = if (darkTheme) IcuOledNightScheme else DaylightScheme,
            content = content,
        )
    }
}
