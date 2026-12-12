package dev.convex.embedded.notes

import android.provider.Settings
import androidx.compose.foundation.Canvas
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * The sign-in's mosaic, as `demos/notes/lib/mosaic.ts` draws it: a smooth warm field of the app
 * icon's orange with amber, gold and brick red, sampled one color per tile into a bitmap one pixel
 * a tile, scaled up without filtering to fill the canvas in whole tiles, with gutters in the page
 * background drawn between them. It drifts slowly and holds still while animations are off.
 */
object Mosaic {
    val phone = 22.dp
    val wide = 30.dp
    /** The narrowest screen that sets the form beside the mosaic, when it is wider than tall. */
    val beside = 768.dp

    private class Blob(val x: Double, val y: Double, val radius: Double, val color: (Palette) -> Color)

    private val blobs = listOf(
        Blob(0.2, 0.15, 0.3) { it.mosaicEmber },
        Blob(0.85, 0.2, 0.28) { it.mosaicAmber },
        Blob(0.6, 0.45, 0.22) { it.mosaicBrick },
        Blob(0.25, 0.7, 0.26) { it.mosaicGold },
        Blob(0.85, 0.85, 0.3) { it.mosaicFlame },
        Blob(0.45, 0.95, 0.24) { it.mosaicOchre },
        Blob(0.05, 0.45, 0.22) { it.mosaicSand },
    )

    /** The field's `cols` by `rows` tiles at `time` milliseconds, one pixel a tile. */
    private fun image(colors: Palette, cols: Int, rows: Int, time: Double): ImageBitmap {
        val rgb = blobs.map { blob -> blob.color(colors).let { doubleArrayOf(it.red * 255.0, it.green * 255.0, it.blue * 255.0) } }
        val centres = blobs.mapIndexed { at, blob ->
            Pair(blob.x + 0.08 * sin(time * 0.00021 + at * 1.7), blob.y + 0.08 * cos(time * 0.00017 + at * 2.3))
        }
        val pixels = IntArray(cols * rows)
        for (y in 0 until rows) for (x in 0 until cols) {
            val sum = DoubleArray(3)
            var total = 0.0
            blobs.forEachIndexed { at, blob ->
                val dx = (x + 0.5) / cols - centres[at].first
                val dy = (y + 0.5) / rows - centres[at].second
                val d = sqrt(dx * dx + dy * dy) / blob.radius
                val weight = exp(-d * d * 1.6) + 0.01
                for (c in 0..2) sum[c] += rgb[at][c] * weight
                total += weight
            }
            pixels[y * cols + x] = Color(
                (sum[0] / total).roundToInt().coerceIn(0, 255),
                (sum[1] / total).roundToInt().coerceIn(0, 255),
                (sum[2] / total).roundToInt().coerceIn(0, 255),
            ).toArgb()
        }
        return android.graphics.Bitmap.createBitmap(pixels, cols, rows, android.graphics.Bitmap.Config.ARGB_8888).asImageBitmap()
    }

    @Composable
    fun Field(tile: Dp, modifier: Modifier = Modifier) {
        val colors = palette
        val gutterColor = MaterialTheme.colorScheme.surface
        val resolver = LocalContext.current.contentResolver
        val still = remember { Settings.Global.getFloat(resolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
        var time by remember { mutableLongStateOf(0L) }
        LaunchedEffect(still) {
            if (still) return@LaunchedEffect
            var painted = Long.MIN_VALUE / 2
            while (true) withFrameMillis { now -> if (now - painted >= 120) { painted = now; time = now } }
        }
        Canvas(modifier.clearAndSetSemantics {}) {
            val side = tile.toPx()
            val cols = max(1, (size.width / side).roundToInt())
            val rows = max(1, (size.height / side).roundToInt())
            val image = image(colors, cols, rows, time.toDouble())
            drawImage(image, dstSize = IntSize(size.width.roundToInt(), size.height.roundToInt()), dstOffset = IntOffset.Zero, filterQuality = FilterQuality.None)
            val gutter = max(2f, (tile.value / 16f).roundToInt().toFloat()) * density
            val width = size.width / cols
            val height = size.height / rows
            for (col in 1 until cols) drawRect(gutterColor, Offset(col * width - gutter / 2, 0f), Size(gutter, size.height))
            for (row in 1 until rows) drawRect(gutterColor, Offset(0f, row * height - gutter / 2), Size(size.width, gutter))
        }
    }
}
