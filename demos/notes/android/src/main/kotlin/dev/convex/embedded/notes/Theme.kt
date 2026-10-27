package dev.convex.embedded.notes

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.expressiveLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext

/**
 * Material 3 Expressive: the wallpaper's dynamic color where the platform has it (Android 12 and
 * later), else the Expo demo's warm palette (`demos/notes/native/src/theme.ts`) in the dark.
 */
@Composable
fun NotesTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val colors = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
            if (dark) dynamicDarkColorScheme(LocalContext.current) else dynamicLightColorScheme(LocalContext.current)
        dark -> warm
        else -> expressiveLightColorScheme()
    }
    MaterialExpressiveTheme(colorScheme = colors, motionScheme = MotionScheme.expressive(), content = content)
}

private val warm: ColorScheme = darkColorScheme(
    primary = Color(0xffb8c4ff),
    onPrimary = Color(0xff1d2c61),
    primaryContainer = Color(63, 82, 149),
    onPrimaryContainer = Color.White,
    background = Color(0xff1e1c1a),
    surface = Color(0xff1e1c1a),
    onSurface = Color.White,
    onSurfaceVariant = Color(0xffb9b1aa),
    surfaceContainerLow = Color(0xff2a2825),
    surfaceContainer = Color(0xff2a2825),
    surfaceContainerHigh = Color(0xff3c3a37),
    outlineVariant = Color(163, 156, 148).copy(alpha = 0.3f),
    errorContainer = Color(0xff6b211f),
    onErrorContainer = Color(0xffffcac1),
)

/** The status tones Material has no role for: a link that holds, and writes kept on the device. */
object Tones {
    val synced: Color
        @Composable @ReadOnlyComposable
        get() = if (dark) Color(0xffb4ec92) else Color(0xff2e6b1f)

    val offline: Color
        @Composable @ReadOnlyComposable
        get() = if (dark) Color(0xffe6e2a8) else Color(0xff6f5d00)

    private val dark: Boolean
        @Composable @ReadOnlyComposable
        get() = MaterialTheme.colorScheme.surface.luminance() < 0.5f
}
