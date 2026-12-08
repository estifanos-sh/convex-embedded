package dev.convex.android

import dev.convex.embedded.wire.WatchEdit
import org.junit.Test
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import kotlinx.serialization.json.JsonArray

/**
 * The gate rows of how a landing writes (docs/spec/queries/watches.yaml, Shared): references a
 * landing of k edits places in the containers it writes, and landings a publish runs for S
 * subscribers. Counted work, no clock.
 */
class AppliedBench {
    private fun list(rows: Int) =
        tree((0 until rows).joinToString(",", "{\"rows\":[", "]}") { "{\"id\":$it,\"title\":\"t$it\"}" }.toByteArray())

    private fun puts(texts: List<String>) = tree(texts.joinToString(",", "[", "]").toByteArray()) as JsonArray

    private fun report(row: String, rows: Int, edits: Int, landing: Applied): Double {
        val ratio = landing.references.toDouble() / (rows + edits)
        println("rows=$rows $row edits=$edits refs=${landing.references} containers=${landing.containers} refs/(R+k)=${"%.2f".format(ratio)}")
        return ratio
    }

    @Test
    fun sets() {
        for (rows in listOf(1_000, 10_000)) {
            val count = rows / 100
            val edits = (0 until count).map { WatchEdit.Set(listOf("rows", (it * 100).toString(), "title")) }
            val landing = Applied()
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
            val landing = Applied()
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

    @Test
    fun typing() {
        for (length in listOf(10_000, 100_000)) {
            val count = 100
            val base = "a".repeat(length)
            val edits = (0 until count).map { WatchEdit.Text(listOf("note"), (length / 2 + it).toLong(), 0, "x") }
            val landing = Applied()
            val landed = landing.apply(tree("{\"note\":\"$base\"}".toByteArray()), edits, puts(emptyList()))
            val expected = base.substring(0, length / 2) + "x".repeat(count) + base.substring(length / 2)
            assertEquals("{\"note\":\"$expected\"}", landed.json(16))
            val ratio = landing.units.toDouble() / (length + count)
            println("text L=$length edits=$count units=${landing.units} units/(L+k)=${"%.2f".format(ratio)}")
            assertTrue(ratio <= 2.0)
        }
    }

    @Test
    fun shared() {
        for (subscribers in listOf(10, 100, 1_000)) {
            val held = list(1_000)
            var reads = 0
            val publication = Publication(null, listOf(WatchEdit.Set(listOf("rows", "0", "title"))), byteArrayOf(0)) {
                reads++
                tree("[\"u\"]".toByteArray())
            }
            repeat(subscribers) { publication.landing(held) }
            println("subscribers=$subscribers landings=${publication.lands} reads=$reads")
            assertEquals(1, publication.lands)
            assertEquals(1, reads)
        }
    }
}
