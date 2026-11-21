package dev.convex.android

import dev.convex.embedded.host.Native
import dev.convex.embedded.wire.CoreAnswer
import dev.convex.embedded.wire.WatchEdit
import java.util.IdentityHashMap
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement

/**
 * One publish of a watch the core shares among its subscribers, read and landed once for every
 * subscriber it reaches (docs/spec/queries/watches.yaml, Shared): each subscriber that holds the
 * same tree gets the same landed tree.
 */
internal class Publication(
    val answer: CoreAnswer?,
    val edits: List<WatchEdit>?,
    private val puts: ByteArray?,
    private val parse: (ByteArray) -> JsonElement = { tree(Native.jsonWrite(it)) },
) {
    class Landed(val tree: JsonElement, val landing: Landing)

    class Whole(val json: ByteArray, val tree: JsonElement)

    private var parsed: JsonArray? = null
    private val landed = IdentityHashMap<JsonElement, Landed?>()
    private val written = IdentityHashMap<JsonElement, String>()
    private var whole: Whole? = null

    /** The landings run: one per distinct tree the subscribers hold. */
    var lands = 0
        private set

    /** What [held] becomes with the edits landed over it, null where they do not land. */
    fun landing(held: JsonElement): Landed? {
        if (landed.containsKey(held)) return landed[held]
        lands++
        val made = try {
            val values = parsed ?: (puts?.let(parse) as? JsonArray ?: throw unlanded()).also { parsed = it }
            val landing = Landing()
            Landed(landing.apply(held, edits ?: throw unlanded(), values), landing)
        } catch (_: Exception) {
            null
        }
        landed[held] = made
        return made
    }

    /** The whole answer [value] encodes: its Convex JSON and tree, read once. */
    fun whole(value: ByteArray): Whole =
        whole ?: Native.jsonWrite(value).let { Whole(it, tree(it)) }.also { whole = it }

    /** The JSON of a landed [tree], written once. */
    fun json(tree: JsonElement, capacity: Int): String = written.getOrPut(tree) { tree.json(capacity) }
}
