package dev.convex.embedded.notes

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.security.MessageDigest

/**
 * A device's or person's mark (`demos/notes/lib/mark.ts`; [Mark] here is a text mark): a hue and
 * rings of arcs from SHA-256 of its key, the same on every platform so the approval step can
 * compare them. A device's key is its `keys.devices` `device` (64 hex digits) or the same key read
 * from a request text (`docs/spec/sync/keys.yaml`, Texts); a person's is their user id's UTF-8.
 */
class Sigil(val hue: Int, val rings: List<List<Arc>>) {
    /** One arc of a ring, in degrees: 0 is +x, clockwise; starts are not wrapped at 360. */
    data class Arc(val start: Double, val sweep: Double)

    /** The geometry in a 100 by 100 box; the small mark is for under 30dp. Ring `k` draws at `1 - 0.18 k`. */
    enum class Scale(val radii: List<Double>, val stroke: Float, val gap: Double, val dot: Float) {
        Large(listOf(42.0, 30.0, 18.0), 7.5f, 22.0, 6f),
        Small(listOf(40.0, 22.0), 11f, 34.0, 7f),
    }

    enum class Subject(val domain: String) {
        Device("convex-embedded-notes/mark\u0000"),
        Person("convex-embedded-notes/person\u0000"),
    }

    companion object {
        private const val SYMBOLS = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"

        fun decode(key: String, scale: Scale = Scale.Large, subject: Subject = Subject.Device): Sigil? {
            val bytes = if (subject == Subject.Person) key.toByteArray(Charsets.UTF_8) else device(key) ?: return null
            val digest = MessageDigest.getInstance("SHA-256")
            digest.update(subject.domain.toByteArray(Charsets.UTF_8))
            val h = digest.digest(bytes)
            val rings = scale.radii.indices.map { k ->
                val b = IntArray(6) { h[1 + 6 * k + it].toInt() and 0xff }
                val cuts = 2 + b[0] % 3
                val weights = List(cuts) { 0.4 + b[2 + it] / 256.0 }
                val total = weights.sum()
                val free = 360 - cuts * scale.gap
                var at = b[1] / 256.0 * 360
                weights.map { weight ->
                    val sweep = free * weight / total
                    Arc(at, sweep).also { at += sweep + scale.gap }
                }
            }
            return Sigil((h[0].toInt() and 0xff) % 6, rings)
        }

        /** A device's 32 key bytes from its hex `device` or a request text (Texts), else null. */
        fun device(text: String): ByteArray? {
            val bare = text.filter { it != '-' && !it.isWhitespace() }
            if (bare.length == 64 && bare.all { it.isDigit() || it.lowercaseChar() in 'a'..'f' }) {
                return ByteArray(32) { bare.substring(2 * it, 2 * it + 2).toInt(16).toByte() }
            }
            val symbols = bare.uppercase().replace('O', '0').replace('I', '1').replace('L', '1')
            if (symbols.length != 103) return null
            val bits = BooleanArray(symbols.length * 5)
            for ((at, symbol) in symbols.withIndex()) {
                val value = SYMBOLS.indexOf(symbol)
                if (value < 0) return null
                for (shift in 0 until 5) bits[at * 5 + shift] = (value shr (4 - shift)) and 1 == 1
            }
            if (bits[0] || bits[1] || bits[2]) return null
            return ByteArray(32) { byte ->
                var value = 0
                for (bit in 0 until 8) value = (value shl 1) or (if (bits[3 + 8 * byte + bit]) 1 else 0)
                value.toByte()
            }
        }
    }
}

/** A device's mark at [size], in its hue; nothing while [key] is no device key. */
@Composable
fun DeviceMark(key: String?, size: Dp, modifier: Modifier = Modifier) {
    val scale = if (size < 30.dp) Sigil.Scale.Small else Sigil.Scale.Large
    val sigil = remember(key, scale) { key?.let { Sigil.decode(it, scale) } }
    val hues = palette.deviceHues
    Canvas(modifier.size(size).clearAndSetSemantics {}) {
        val shown = sigil ?: return@Canvas
        val color = hues[shown.hue]
        val unit = this.size.minDimension / 100f
        val center = Offset(this.size.width / 2, this.size.height / 2)
        for ((k, ring) in shown.rings.withIndex()) {
            val radius = scale.radii[k].toFloat() * unit
            for (arc in ring) {
                drawArc(
                    color,
                    startAngle = arc.start.toFloat(),
                    sweepAngle = arc.sweep.toFloat(),
                    useCenter = false,
                    topLeft = Offset(center.x - radius, center.y - radius),
                    size = Size(radius * 2, radius * 2),
                    alpha = 1f - 0.18f * k,
                    style = Stroke(scale.stroke * unit, cap = StrokeCap.Round),
                )
            }
        }
        drawCircle(color, radius = scale.dot * unit, center = center)
    }
}

/** A person's mark: their initial on a disc of the mark hues, keyed by their user id. */
@Composable
fun PersonMark(user: UserId, name: String, size: Dp, modifier: Modifier = Modifier) {
    val hue = remember(user) { Sigil.decode(user.raw, subject = Sigil.Subject.Person)?.hue ?: 0 }
    Box(modifier.size(size).background(palette.deviceHues[hue], CircleShape).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
        Text(
            name.trim().take(1).uppercase(),
            style = MaterialTheme.typography.labelLarge.copy(fontSize = MaterialTheme.typography.labelLarge.fontSize * (size.value / 32f), fontWeight = FontWeight.Medium),
            color = palette.backgroundSecondary,
        )
    }
}
