package dev.convex.embedded.notes

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalContext

/**
 * Material 3 as Android draws it: the person's dynamic colour (Material You) from Android 12 on,
 * and Material's baseline scheme, the one its seed generates, before that. The system's Roboto in
 * Material's own type scale. The demos' palette (`demos/notes/lib/theme.ts`) stays for the roles
 * Material has none for: the device and person marks, and the sign-in's mosaic.
 */
@Composable
fun NotesTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val palette = if (dark) Theme.dark else Theme.light
    val context = LocalContext.current
    val scheme = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        dark -> darkColorScheme()
        else -> lightColorScheme()
    }
    CompositionLocalProvider(LocalPalette provides palette) {
        MaterialTheme(colorScheme = scheme, typography = Typography(), content = content)
    }
}

/** The theme's palette, for the roles Material has none for: the marks' hues above all. */
val palette: Palette
    @Composable @ReadOnlyComposable
    get() = LocalPalette.current

private val LocalPalette = staticCompositionLocalOf { Theme.light }
