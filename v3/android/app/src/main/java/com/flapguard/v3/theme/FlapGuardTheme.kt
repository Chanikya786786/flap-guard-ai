package com.flapguard.v3.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

object FlapGuardPalette {
    // Light clinical tokens (WCAG 2.2 AA/AAA verified)
    const val LIGHT_BG_PAGE = 0xFFF8FAFC
    const val LIGHT_BG_SURFACE = 0xFFFFFFFF
    const val LIGHT_TEXT_PRIMARY = 0xFF0F172A
    const val LIGHT_TEXT_SECONDARY = 0xFF334155
    const val LIGHT_ACCENT_BG = 0xFF1D4ED8
    const val LIGHT_ACCENT_TEXT = 0xFFFFFFFF
    const val LIGHT_OK_BG = 0xFF14532D
    const val LIGHT_WARN_BG = 0xFF78350F
    const val LIGHT_DANGER_BG = 0xFF991B1B

    // OLED Dark clinical tokens (#000000 true black for dark ICU bedside wards)
    const val OLED_BG_PAGE = 0xFF000000
    const val OLED_BG_SURFACE = 0xFF0B1117
    const val OLED_TEXT_PRIMARY = 0xFFF8FAFC
    const val OLED_TEXT_SECONDARY = 0xFFCBD5E1
    const val OLED_ACCENT_BG = 0xFF93C5FD
    const val OLED_ACCENT_TEXT = 0xFF020617
    const val OLED_OK_BG = 0xFF86EFAC
    const val OLED_OK_TEXT = 0xFF052E16
    const val OLED_WARN_BG = 0xFFFDE047
    const val OLED_WARN_TEXT = 0xFF1C1917
    const val OLED_DANGER_BG = 0xFFFCA5A5
    const val OLED_DANGER_TEXT = 0xFF450A0A
}

private val LightColors = lightColorScheme(
    primary = Color(FlapGuardPalette.LIGHT_ACCENT_BG),
    onPrimary = Color(FlapGuardPalette.LIGHT_ACCENT_TEXT),
    background = Color(FlapGuardPalette.LIGHT_BG_PAGE),
    onBackground = Color(FlapGuardPalette.LIGHT_TEXT_PRIMARY),
    surface = Color(FlapGuardPalette.LIGHT_BG_SURFACE),
    onSurface = Color(FlapGuardPalette.LIGHT_TEXT_PRIMARY),
    surfaceVariant = Color(0xFFF1F5F9),
    onSurfaceVariant = Color(FlapGuardPalette.LIGHT_TEXT_SECONDARY),
    error = Color(FlapGuardPalette.LIGHT_DANGER_BG),
    onError = Color.White,
)

private val OledDarkColors = darkColorScheme(
    primary = Color(FlapGuardPalette.OLED_ACCENT_BG),
    onPrimary = Color(FlapGuardPalette.OLED_ACCENT_TEXT),
    background = Color(FlapGuardPalette.OLED_BG_PAGE),
    onBackground = Color(FlapGuardPalette.OLED_TEXT_PRIMARY),
    surface = Color(FlapGuardPalette.OLED_BG_SURFACE),
    onSurface = Color(FlapGuardPalette.OLED_TEXT_PRIMARY),
    surfaceVariant = Color(0xFF111923),
    onSurfaceVariant = Color(FlapGuardPalette.OLED_TEXT_SECONDARY),
    error = Color(FlapGuardPalette.OLED_DANGER_BG),
    onError = Color(FlapGuardPalette.OLED_DANGER_TEXT),
)

@Composable
fun FlapGuardTheme(
    oledDark: Boolean,
    content: @Composable () -> Unit,
) {
    MaterialTheme(
        colorScheme = if (oledDark) OledDarkColors else LightColors,
        content = content,
    )
}
