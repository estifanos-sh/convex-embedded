package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.wire.CoreAnswer
import sh.estifanos.convex.embedded.wire.WatchEdit
import java.util.IdentityHashMap
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement

/// docs/spec/runtime/kotlin.yaml, Applied
internal class Publication(
    val answer: CoreAnswer?,
    val edits: List<WatchEdit>?,
    private val puts: ByteArray?,
    private val parse: (ByteArray) -> JsonElement = ::values,
) {
    class Landed(val tree: JsonElement, val landing: Applied)

    private var parsed: JsonArray? = null
    private val landed = IdentityHashMap<JsonElement, Landed?>()
    private val written = IdentityHashMap<JsonElement, String>()
    private var whole: JsonElement? = null

    /// docs/spec/runtime/kotlin.yaml, Applied
    var lands = 0
        private set

    /// docs/spec/runtime/kotlin.yaml, Applied
    fun landing(held: JsonElement): Landed? {
        if (landed.containsKey(held)) return landed[held]
        lands++
        val made = try {
            val values = parsed ?: (puts?.let(parse) as? JsonArray ?: throw unlanded()).also { parsed = it }
            val landing = Applied()
            Landed(landing.apply(held, edits ?: throw unlanded(), values), landing)
        } catch (_: Exception) {
            null
        }
        landed[held] = made
        return made
    }

    /// docs/spec/runtime/kotlin.yaml, Applied
    fun whole(value: ByteArray): JsonElement = whole ?: values(value).also { whole = it }

    /// docs/spec/runtime/kotlin.yaml, Applied
    fun json(tree: JsonElement, capacity: Int): String = written.getOrPut(tree) { tree.json(capacity) }
}
