package dev.convex.embedded.notes

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.em

/**
 * Material 3 Expressive in the demos' one theme (`demos/notes/lib/theme.ts`): its palette in the
 * system's light or dark appearance (or the one [dark] pins), mapped onto Material's roles with
 * tonal elevation off so Material never tints the paper, and Figtree in the type scale of
 * the workspace design’s §8.3.
 */
@Composable
fun NotesTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val palette = if (dark) Theme.dark else Theme.light
    CompositionLocalProvider(LocalPalette provides palette, LocalDark provides dark) {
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

/** Whether the dark palette is shown: elevation is a lighter surface there, never a shadow. */
val darkTheme: Boolean
    @Composable @ReadOnlyComposable
    get() = LocalDark.current

private val LocalPalette = staticCompositionLocalOf { Theme.light }
private val LocalDark = staticCompositionLocalOf { false }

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
        surfaceTint = Color.Transparent,
        surfaceBright = backgroundSecondary,
        surfaceDim = backgroundPrimary,
        surfaceContainerLowest = backgroundSecondary,
        surfaceContainerLow = backgroundSecondary,
        surfaceContainer = backgroundSecondary,
        surfaceContainerHigh = if (dark) backgroundTertiary else backgroundSecondary,
        surfaceContainerHighest = backgroundTertiary,
        inverseSurface = contentPrimary,
        inverseOnSurface = backgroundPrimary,
        outline = lineEmphasis,
        outlineVariant = lineStandard,
        error = statusRejected,
        onError = contentOnAccent,
        errorContainer = backgroundError,
        onErrorContainer = contentError,
        scrim = backgroundScrim,
    )
}

private val shapes = Shapes(
    extraSmall = RoundedCornerShape(Theme.radiusInline),
    small = RoundedCornerShape(Theme.radiusSmall),
    medium = RoundedCornerShape(Theme.radiusMedium),
    large = RoundedCornerShape(Theme.radiusMedium),
    extraLarge = RoundedCornerShape(Theme.radiusLarge),
)

val figtree = FontFamily(
    Font(R.font.figtree_regular, FontWeight.Normal),
    Font(R.font.figtree_medium, FontWeight.Medium),
    Font(R.font.figtree_semibold, FontWeight.SemiBold),
    Font(R.font.figtree_bold, FontWeight.Bold),
)

private fun style(size: TextUnit, weight: FontWeight, leading: TextUnit, tracking: TextUnit = Theme.trackingBase): TextStyle =
    TextStyle(fontFamily = figtree, fontSize = size, fontWeight = weight, lineHeight = leading, letterSpacing = tracking)

/** The type hierarchy every screen uses (§8.3), each role one style on every platform; leadings tight 1.2, body 1.5, text 1.6. */
object Type {
    private val tight = 1.2.em
    private val loose = 1.5.em

    val display = style(Theme.sizeDisplay, FontWeight.Bold, tight, Theme.trackingDisplay)
    val heading1 = style(Theme.sizeHeading1, FontWeight.SemiBold, tight, Theme.trackingHeading)
    val heading2 = style(Theme.sizeHeading2, FontWeight.SemiBold, tight, Theme.trackingHeading)
    val heading3 = style(Theme.sizeHeading3, FontWeight.SemiBold, tight, Theme.trackingHeading)
    val text = style(Theme.sizeText, FontWeight.Normal, 1.6.em)
    val body = style(Theme.sizeBody, FontWeight.Normal, loose)
    val title = style(Theme.sizeTitle, FontWeight.SemiBold, tight)
    val headline = style(Theme.sizeHeadline, FontWeight.SemiBold, tight)
    val label = style(Theme.sizeLabel, FontWeight.Medium, tight)
    val footnote = style(Theme.sizeFootnote, FontWeight.Normal, loose)
    val caption = style(Theme.sizeCaption, FontWeight.Medium, tight)
    val mono = TextStyle(fontFamily = FontFamily.Monospace, fontSize = Theme.sizeLabel, lineHeight = loose)
}

private val typography = Typography().run {
    Typography(
        displayLarge = displayLarge.copy(fontFamily = figtree),
        displayMedium = displayMedium.copy(fontFamily = figtree),
        displaySmall = Type.display,
        headlineLarge = Type.display,
        headlineMedium = Type.heading1,
        headlineSmall = Type.heading2,
        titleLarge = Type.title,
        titleMedium = Type.headline,
        titleSmall = Type.label.copy(fontWeight = FontWeight.SemiBold),
        bodyLarge = Type.text,
        bodyMedium = Type.body,
        bodySmall = Type.footnote,
        labelLarge = Type.label,
        labelMedium = Type.caption,
        labelSmall = Type.caption,
        displayLargeEmphasized = displayLargeEmphasized.copy(fontFamily = figtree),
        displayMediumEmphasized = displayMediumEmphasized.copy(fontFamily = figtree),
        displaySmallEmphasized = Type.display,
        headlineLargeEmphasized = Type.display,
        headlineMediumEmphasized = Type.display,
        headlineSmallEmphasized = Type.heading2,
        titleLargeEmphasized = Type.title,
        titleMediumEmphasized = Type.headline,
        titleSmallEmphasized = Type.label.copy(fontWeight = FontWeight.SemiBold),
        bodyLargeEmphasized = Type.text.copy(fontWeight = FontWeight.Medium),
        bodyMediumEmphasized = Type.body.copy(fontWeight = FontWeight.Medium),
        bodySmallEmphasized = Type.footnote.copy(fontWeight = FontWeight.Medium),
        labelLargeEmphasized = Type.label.copy(fontWeight = FontWeight.SemiBold),
        labelMediumEmphasized = Type.caption.copy(fontWeight = FontWeight.SemiBold),
        labelSmallEmphasized = Type.caption.copy(fontWeight = FontWeight.SemiBold),
    )
}
