package dev.convex.embedded.notes

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color

/**
 * Material 3 in the demos' one theme (`demos/notes/lib/theme.ts`): ink on paper, porcelain for
 * what sits on the page, the system's Roboto in Material's own type scale, and no colour but the
 * device and person marks. Tonal elevation is off so Material never tints a surface.
 */
@Composable
fun NotesTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val palette = if (dark) Theme.dark else Theme.light
    CompositionLocalProvider(LocalPalette provides palette) {
        MaterialTheme(colorScheme = palette.scheme(dark), typography = Typography(), content = content)
    }
}

/** The theme's palette, for the roles Material has none for: the marks' hues above all. */
val palette: Palette
    @Composable @ReadOnlyComposable
    get() = LocalPalette.current

private val LocalPalette = staticCompositionLocalOf { Theme.light }

private fun Palette.scheme(dark: Boolean): ColorScheme {
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = accentBase,
        onPrimary = contentOnAccent,
        primaryContainer = backgroundPrimary,
        onPrimaryContainer = contentPrimary,
        inversePrimary = backgroundSecondary,
        secondary = contentSecondary,
        onSecondary = backgroundSecondary,
        secondaryContainer = backgroundPrimary,
        onSecondaryContainer = contentPrimary,
        tertiary = contentPrimary,
        onTertiary = backgroundSecondary,
        tertiaryContainer = backgroundPrimary,
        onTertiaryContainer = contentPrimary,
        background = backgroundSecondary,
        onBackground = contentPrimary,
        surface = backgroundSecondary,
        onSurface = contentPrimary,
        surfaceVariant = backgroundPrimary,
        onSurfaceVariant = contentSecondary,
        surfaceTint = Color.Transparent,
        surfaceBright = backgroundSecondary,
        surfaceDim = backgroundPrimary,
        surfaceContainerLowest = backgroundSecondary,
        surfaceContainerLow = backgroundTertiary,
        surfaceContainer = backgroundTertiary,
        surfaceContainerHigh = backgroundTertiary,
        surfaceContainerHighest = backgroundPrimary,
        inverseSurface = contentPrimary,
        inverseOnSurface = backgroundSecondary,
        outline = lineEmphasis,
        outlineVariant = lineStandard,
        error = contentError,
        onError = backgroundSecondary,
        errorContainer = backgroundError,
        onErrorContainer = contentError,
        scrim = backgroundScrim,
    )
}
