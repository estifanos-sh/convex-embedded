package dev.convex.embedded.notes

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight

/**
 * Material 3 Expressive in the demos' one theme (`demos/notes/lib/theme.ts`): its palette in the
 * system's light or dark appearance, mapped onto Material's roles, and Figtree for every style.
 */
@Composable
fun NotesTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val palette = if (dark) Theme.dark else Theme.light
    CompositionLocalProvider(LocalPalette provides palette) {
        MaterialExpressiveTheme(
            colorScheme = palette.scheme(dark),
            motionScheme = MotionScheme.expressive(),
            shapes = shapes,
            typography = typography,
            content = content,
        )
    }
}

/** The theme's palette, for the roles Material has none for: status tones, stripes, color marks. */
val palette: Palette
    @Composable @ReadOnlyComposable
    get() = LocalPalette.current

private val LocalPalette = staticCompositionLocalOf { Theme.light }

private fun Palette.scheme(dark: Boolean): ColorScheme {
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = accentBase,
        onPrimary = contentOnAccent,
        primaryContainer = backgroundSelected,
        onPrimaryContainer = contentPrimary,
        inversePrimary = accentPressed,
        secondary = contentSecondary,
        onSecondary = backgroundSecondary,
        secondaryContainer = backgroundTertiary,
        onSecondaryContainer = contentPrimary,
        tertiary = stripePlum,
        tertiaryContainer = backgroundTertiary,
        onTertiaryContainer = contentPrimary,
        background = backgroundPrimary,
        onBackground = contentPrimary,
        surface = backgroundPrimary,
        onSurface = contentPrimary,
        surfaceVariant = backgroundTertiary,
        onSurfaceVariant = contentSecondary,
        surfaceTint = accentBase,
        surfaceBright = backgroundSecondary,
        surfaceDim = backgroundPrimary,
        surfaceContainerLowest = backgroundSecondary,
        surfaceContainerLow = backgroundSecondary,
        surfaceContainer = backgroundSecondary,
        surfaceContainerHigh = backgroundTertiary,
        surfaceContainerHighest = backgroundTertiary,
        inverseSurface = contentPrimary,
        inverseOnSurface = backgroundPrimary,
        outline = lineEmphasis,
        outlineVariant = lineStandard,
        error = statusRejected,
        onError = contentOnAccent,
        errorContainer = backgroundError,
        onErrorContainer = contentError,
    )
}

private val shapes = Shapes(
    extraSmall = RoundedCornerShape(Theme.radiusInline),
    small = RoundedCornerShape(Theme.radiusSmall),
    medium = RoundedCornerShape(Theme.radiusSmall),
    large = RoundedCornerShape(Theme.radiusMedium),
    extraLarge = RoundedCornerShape(Theme.radiusLarge),
)

private val figtree = FontFamily(
    Font(R.font.figtree_regular, FontWeight.Normal),
    Font(R.font.figtree_medium, FontWeight.Medium),
    Font(R.font.figtree_semibold, FontWeight.SemiBold),
    Font(R.font.figtree_bold, FontWeight.Bold),
)

private fun TextStyle.figtree(): TextStyle = copy(fontFamily = figtree)

private val typography = Typography().run {
    Typography(
        displayLarge = displayLarge.figtree(),
        displayMedium = displayMedium.figtree(),
        displaySmall = displaySmall.figtree(),
        headlineLarge = headlineLarge.figtree(),
        headlineMedium = headlineMedium.figtree(),
        headlineSmall = headlineSmall.figtree(),
        titleLarge = titleLarge.figtree(),
        titleMedium = titleMedium.figtree(),
        titleSmall = titleSmall.figtree(),
        bodyLarge = bodyLarge.figtree(),
        bodyMedium = bodyMedium.figtree(),
        bodySmall = bodySmall.figtree(),
        labelLarge = labelLarge.figtree(),
        labelMedium = labelMedium.figtree(),
        labelSmall = labelSmall.figtree(),
        displayLargeEmphasized = displayLargeEmphasized.figtree(),
        displayMediumEmphasized = displayMediumEmphasized.figtree(),
        displaySmallEmphasized = displaySmallEmphasized.figtree(),
        headlineLargeEmphasized = headlineLargeEmphasized.figtree(),
        headlineMediumEmphasized = headlineMediumEmphasized.figtree(),
        headlineSmallEmphasized = headlineSmallEmphasized.figtree(),
        titleLargeEmphasized = titleLargeEmphasized.figtree(),
        titleMediumEmphasized = titleMediumEmphasized.figtree(),
        titleSmallEmphasized = titleSmallEmphasized.figtree(),
        bodyLargeEmphasized = bodyLargeEmphasized.figtree(),
        bodyMediumEmphasized = bodyMediumEmphasized.figtree(),
        bodySmallEmphasized = bodySmallEmphasized.figtree(),
        labelLargeEmphasized = labelLargeEmphasized.figtree(),
        labelMediumEmphasized = labelMediumEmphasized.figtree(),
        labelSmallEmphasized = labelSmallEmphasized.figtree(),
    )
}
