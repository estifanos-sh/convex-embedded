package dev.convex.android

import dev.convex.embedded.wire.WatchEdit
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Test
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement

/**
 * The gate rows of how a landing writes (docs/spec/queries/watches.yaml, Shared): references a
 * landing of k edits places in the containers it writes, and landings a publish runs for S
 * subscribers. Counted work, no clock.
 */
class AppliedBench {
    private fun list(rows: Int) =
        Input.Object(listOf("rows" to Input.Array((0 until rows).map { row(it, "t$it") }))).node()

    private fun row(id: Int, title: String) = Input.Object(listOf("id" to Input.Number(id.toDouble()), "title" to Input.Text(title)))

    private fun puts(items: List<Input>) = Input.Array(items).node() as JsonArray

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
            val landed = landing.apply(list(rows), edits, puts((0 until count).map { Input.Text("u$it") }))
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
            val landed = landing.apply(list(rows), edits, puts((0 until count).map { row(it + rows, "n") }))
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
            val landed = landing.apply(Input.Object(listOf("note" to Input.Text(base))).node(), edits, puts(emptyList()))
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
                Input.Array(listOf(Input.Text("u"))).node()
            }
            repeat(subscribers) { publication.landing(held) }
            println("subscribers=$subscribers landings=${publication.lands} reads=$reads")
            assertEquals(1, publication.lands)
            assertEquals(1, reads)
        }
    }
}

/** An input in the value encoding (`Value` in `crates/value`) the core answers in, each object's keys ascending. */
sealed class Input {
    class Number(val value: Double) : Input()
    class Text(val value: String) : Input()
    class Array(val items: List<Input>) : Input()
    class Object(val fields: List<Pair<String, Input>>) : Input()

    fun node(): JsonElement = values(ByteArrayOutputStream().also { write(it) }.toByteArray())

    private fun write(out: ByteArrayOutputStream) {
        when (this) {
            is Number -> {
                out.write(2)
                out.write(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putDouble(value).array())
            }
            is Text -> {
                out.write(5)
                text(value, out)
            }
            is Array -> {
                out.write(7)
                varint(items.size, out)
                for (item in items) item.write(out)
            }
            is Object -> {
                out.write(8)
                varint(fields.size, out)
                for ((key, value) in fields) {
                    text(key, out)
                    value.write(out)
                }
            }
        }
    }

    private fun text(text: String, out: ByteArrayOutputStream) {
        val bytes = text.toByteArray()
        varint(bytes.size, out)
        out.write(bytes)
    }

    private fun varint(value: Int, out: ByteArrayOutputStream) {
        var rest = value
        while (rest >= 0x80) {
            out.write(rest and 0x7f or 0x80)
            rest = rest ushr 7
        }
        out.write(rest)
    }
}
