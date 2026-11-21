package dev.convex.android

import dev.convex.embedded.wire.WatchEdit
import org.junit.Test
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import kotlinx.serialization.json.JsonArray

/**
 * The gate rows of how a landing writes (docs/spec/queries/watches.yaml, Shared): references a
 * landing of k edits places in the containers it writes. Counted work, no clock.
 */
class LandingBench {
    private fun list(rows: Int) =
        tree((0 until rows).joinToString(",", "{\"rows\":[", "]}") { "{\"id\":$it,\"title\":\"t$it\"}" }.toByteArray())

    private fun puts(texts: List<String>) = tree(texts.joinToString(",", "[", "]").toByteArray()) as JsonArray

    private fun report(row: String, rows: Int, edits: Int, landing: Landing): Double {
        val ratio = landing.references.toDouble() / (rows + edits)
        println("rows=$rows $row edits=$edits refs=${landing.references} containers=${landing.containers} refs/(R+k)=${"%.2f".format(ratio)}")
        return ratio
    }

    @Test
    fun sets() {
        for (rows in listOf(1_000, 10_000)) {
            val count = rows / 100
            val edits = (0 until count).map { WatchEdit.Set(listOf("rows", (it * 100).toString(), "title")) }
            val landing = Landing()
            val landed = landing.apply(list(rows), edits, puts((0 until count).map { "\"u$it\"" }))
            val expected = (0 until rows).joinToString(",", "{\"rows\":[", "]}") {
                "{\"id\":$it,\"title\":\"" + (if (it % 100 == 0 && it / 100 < count) "u${it / 100}" else "t$it") + "\"}"
            }
            assertEquals(expected, landed.json(16))
            assertTrue(report("set", rows, count, landing) <= 2.0)
        }
    }

    @Test
    fun splices() {
        for (rows in listOf(1_000, 10_000)) {
            val count = rows / 100
            val edits = (0 until count).map { WatchEdit.Splice(listOf("rows"), it * 101L, 0, 1) }
            val landing = Landing()
            val landed = landing.apply(list(rows), edits, puts((0 until count).map { "{\"id\":${it + rows},\"title\":\"n\"}" }))
            val expected = ArrayList<String>()
            var original = 0
            while (expected.size < rows + count) {
                if (expected.size % 101 == 0) {
                    expected.add("{\"id\":${rows + expected.size / 101},\"title\":\"n\"}")
                } else {
                    expected.add("{\"id\":$original,\"title\":\"t$original\"}")
                    original++
                }
            }
            assertEquals(expected.joinToString(",", "{\"rows\":[", "]}"), landed.json(16))
            assertTrue(report("splice", rows, count, landing) <= 2.0)
        }
    }
}
