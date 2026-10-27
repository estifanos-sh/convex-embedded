package dev.convex.embedded.notes

import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.convex.android.ConvexClient
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.doubleOrNull

/**
 * A document's title as the field shows it, each keystroke written by `documents:editTitle` as
 * the edit from what the field showed before, as the web and Expo demos write it
 * (`demos/notes/lib/title.ts`). A keystroke typed while a write runs is written once that write
 * commits, so writes never overlap and the latest text always lands.
 */
class Title(
    private val scope: CoroutineScope,
    private val edit: suspend (base: String?, next: String) -> Unit,
) {
    private class Desired(val next: String, val base: String?, val since: Long)

    /** The base of a write that failed: the draft it was typed over is still unwritten. */
    private class Failed(val base: String?)

    var draft by mutableStateOf("")
        private set
    var saving by mutableStateOf(false)
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    var committed: ((Long) -> Unit)? = null
    private var desired: Desired? = null
    private var failed: Failed? = null
    private var drain: Job? = null

    /** A keystroke: the field now shows [next]. */
    fun type(next: String) {
        if (next == draft) return
        val base = draft
        draft = next
        write(next, base)
    }

    /** A read of the title, shown unless a typed value is still to be written. */
    fun read(title: String) {
        if (!saving && failed == null && title != draft) draft = title
    }

    fun retry() = write(draft, null)

    /** Returns once every keystroke typed so far is committed or has failed. */
    suspend fun settle() {
        drain?.join()
    }

    private fun write(next: String, base: String?) {
        val from = failed?.base ?: base
        failed = null
        failure = null
        val held = desired
        desired = Desired(next, held?.base ?: from, held?.since ?: SystemClock.elapsedRealtimeNanos())
        if (drain != null) return
        saving = true
        drain = scope.launch { run() }
    }

    private suspend fun run() {
        while (true) {
            val job = desired ?: break
            desired = null
            try {
                edit(job.base, job.next)
                committed?.invoke(job.since)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                desired = null
                failed = Failed(job.base)
                failure = describe(error)
            }
        }
        drain = null
        saving = false
    }
}

/** A block row as `documents:blocks` returns it. */
@Serializable
data class BlockRow(
    @SerialName("_id") val id: String,
    val type: String,
    val props: Map<String, JsonElement>,
    val content: Rich,
    val table: JsonElement? = null,
    val children: Children,
) {
    @Serializable
    data class Rich(val text: String, val marks: List<JsonElement>)

    @Serializable
    data class Children(val blocks: List<String>? = null)

    /** Whether the editor shows this block as a line: a block of text, not a table or a file. */
    val line: Boolean
        get() = table == null && type !in setOf("image", "video", "audio", "file")
}

/**
 * A document's body as one text, a line per top-level block of text. Each keystroke is written
 * by `documents:saveBody`, as the web editor writes it: every block the editor shows, each named
 * by its row and marked with the text it last read, the blocks it removed, and the order it
 * last read. Blocks the editor cannot show as text (a table, a file, a nested block) are written
 * back as they are, beside the line before them.
 */
class Body(
    private val scope: CoroutineScope,
    private val client: ConvexClient,
    private val documentId: String,
) {
    private data class Line(val id: String?, val key: String, val text: String)

    var text by mutableStateOf("")
        private set
    var loaded by mutableStateOf(false)
        private set
    var saving by mutableStateOf(false)
        private set
    var failure by mutableStateOf<String?>(null)
        private set

    /** How many blocks the body holds that the editor shows only on the web. */
    var hidden by mutableStateOf(0)
        private set
    var committed: ((Long) -> Unit)? = null
    var changed: (() -> Unit)? = null
    private var lines: List<Line> = emptyList()

    /** The blocks kept beside each line, by the line's key; `""` holds those before the first. */
    private var anchored: MutableMap<String, List<String>> = mutableMapOf()
    private var rows: Map<String, BlockRow> = emptyMap()
    private var baseOrder: List<String> = emptyList()
    private var baseText: MutableMap<String, String> = mutableMapOf()
    private var shown: Set<String> = emptySet()
    private var since: Long? = null
    private var drain: Job? = null
    private val outline = client.live<List<String>>(scope, "documents:outline", mapOf("id" to documentId))
    private val blocks = client.pages<BlockRow>(scope, "documents:blocks", mapOf("id" to documentId), 64.0) { it.id }

    init {
        outline.changed = { read() }
        blocks.changed = { read() }
    }

    /** Whether the body's reads failed, and why. */
    val readFailure: String?
        get() = outline.failure ?: blocks.failure

    fun reopen() {
        outline.reopen()
        blocks.reopen()
    }

    fun close() {
        outline.close()
        blocks.close()
    }

    /** The editor now shows [next]: the lines are matched to the blocks they were, and written. */
    fun edit(next: String) {
        if (next == text) return
        val new = next.split("\n")
        val old = lines
        var prefix = 0
        while (prefix < old.size && prefix < new.size && old[prefix].text == new[prefix]) prefix++
        var suffix = 0
        while (suffix < old.size - prefix && suffix < new.size - prefix &&
            old[old.size - 1 - suffix].text == new[new.size - 1 - suffix]
        ) {
            suffix++
        }
        val was = old.subList(prefix, old.size - suffix)
        val now = new.subList(prefix, new.size - suffix)
        val middle = now.mapIndexed { offset, line ->
            if (offset < was.size) was[offset].copy(text = line) else Line(null, UUID.randomUUID().toString(), line)
        }
        val result = old.subList(0, prefix) + middle + old.subList(old.size - suffix, old.size)
        val before = prefix + middle.size - 1
        val anchor = if (before >= 0) result[before].key else ""
        for (dropped in was.drop(now.size)) {
            anchored[anchor] = anchored[anchor].orEmpty() + anchored.remove(dropped.key).orEmpty()
        }
        lines = result
        text = next
        write()
    }

    /** Returns once every keystroke typed so far is committed or has failed. */
    suspend fun settle() {
        drain?.join()
    }

    fun retry() = write()

    private fun write() {
        failure = null
        if (since == null) since = SystemClock.elapsedRealtimeNanos()
        if (drain != null) return
        saving = true
        drain = scope.launch { run() }
    }

    private suspend fun run() {
        while (true) {
            val started = since ?: break
            since = null
            val writes = writes()
            val written = lines
            val removed = shown - written.mapNotNull { it.id }.toSet()
            val args = mapOf(
                "id" to documentId,
                "blocks" to writes,
                "base" to baseOrder,
                "removed" to removed.sorted(),
            )
            try {
                val created = client.mutation<Map<String, String>>("documents:saveBody", args)
                lines = lines.map { if (it.id == null) it.copy(id = created[it.key]) else it }
                val row = { line: Line -> line.id ?: created[line.key] }
                baseOrder = order(written, written.map { row(it) ?: it.key })
                for (line in written) row(line)?.let { baseText[it] = line.text }
                shown = written.mapNotNull(row).toSet()
                committed?.invoke(started)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                since = null
                failure = describe(error)
            }
        }
        drain = null
        saving = false
        read()
    }

    /** The top-level order the writes spell, each line followed by the blocks kept beside it. */
    private fun order(written: List<Line>, keys: List<String>): List<String> {
        val ids = anchored[""].orEmpty().toMutableList()
        for ((line, key) in written.zip(keys)) {
            ids.add(key)
            ids.addAll(anchored[line.key].orEmpty())
        }
        return ids
    }

    private fun writes(): List<Any?> {
        val writes = anchored[""].orEmpty().mapNotNull(::kept).toMutableList()
        for (line in lines) {
            writes.add(lineWrite(line))
            writes.addAll(anchored[line.key].orEmpty().mapNotNull(::kept))
        }
        return writes
    }

    private fun lineWrite(line: Line): Map<String, Any?> {
        val id = line.id ?: return mapOf(
            "key" to line.key,
            "type" to "paragraph",
            "props" to PARAGRAPH,
            "content" to mapOf("text" to line.text, "marks" to emptyList<Any?>()),
            "children" to emptyList<Any?>(),
        )
        val row = rows[id]
        val base = baseText[id] ?: row?.content?.text ?: ""
        val children = childIds(row)
        return buildMap {
            put("id", id)
            put("key", line.key)
            put("base", mapOf("content" to (line.text != base), "text" to base, "children" to children))
            put("type", row?.type ?: "paragraph")
            put("props", row?.props?.mapValues { it.value.plain() } ?: PARAGRAPH)
            put(
                "content",
                mapOf("text" to line.text, "marks" to shifted(row?.content ?: BlockRow.Rich("", emptyList()), line.text)),
            )
            put("children", children.mapNotNull(::kept))
            row?.table?.let { put("table", it.plain()) }
        }
    }

    /** A block the editor does not change, written as the row holds it. */
    private fun kept(id: String): Map<String, Any?>? {
        val row = rows[id] ?: return null
        val children = childIds(row)
        return buildMap {
            put("id", id)
            put("key", id)
            put("base", mapOf("content" to false, "text" to row.content.text, "children" to children))
            put("type", row.type)
            put("props", row.props.mapValues { it.value.plain() })
            put("content", mapOf("text" to row.content.text, "marks" to row.content.marks.map { it.plain() }))
            put("children", children.mapNotNull(::kept))
            row.table?.let { put("table", it.plain()) }
        }
    }

    private fun childIds(row: BlockRow?): List<String> = row?.children?.blocks.orEmpty().filter { it in rows }

    /** The row's marks moved with the edit from its text to [next], as the deployment moves them. */
    private fun shifted(rich: BlockRow.Rich, next: String): List<Any?> {
        val was = rich.text.codePoints().toArray()
        val now = next.codePoints().toArray()
        var prefix = 0
        while (prefix < was.size && prefix < now.size && was[prefix] == now[prefix]) prefix++
        var suffix = 0
        while (suffix + prefix < was.size && suffix + prefix < now.size &&
            was[was.size - 1 - suffix] == now[now.size - 1 - suffix]
        ) {
            suffix++
        }
        val from = prefix
        val to = was.size - suffix
        val inserted = now.size - prefix - suffix
        val shift = inserted - (to - from)
        return rich.marks.mapNotNull { mark ->
            val fields = (mark as? JsonObject)?.mapValues { it.value.plain() } ?: return@mapNotNull null
            val start = ((mark["from"] as? JsonPrimitive)?.doubleOrNull ?: return@mapNotNull null).toInt()
            val end = ((mark["to"] as? JsonPrimitive)?.doubleOrNull ?: return@mapNotNull null).toInt()
            when {
                end <= from -> fields
                start >= to -> fields + mapOf("from" to (start + shift).toDouble(), "to" to (end + shift).toDouble())
                else -> {
                    val last = maxOf(from + inserted, end + shift)
                    if (last > start) fields + ("to" to last.toDouble()) else null
                }
            }
        }
    }

    /** The rows as the editor shows them, taken once both reads answered and no keystroke waits. */
    private fun read() {
        val order = outline.value ?: return
        if (blocks.status == Pages.Status.LoadingFirstPage) return
        if (blocks.status == Pages.Status.CanLoadMore) return blocks.loadMore()
        if (blocks.status != Pages.Status.Exhausted || saving || since != null) return
        rows = blocks.results.associateBy { it.id }
        val read = mutableListOf<Line>()
        val anchors = mutableMapOf<String, List<String>>()
        var hiding = 0
        val present = mutableListOf<String>()
        for (id in order) {
            val row = rows[id] ?: continue
            present.add(id)
            hiding += descendants(row)
            if (row.line) {
                read.add(Line(id, id, row.content.text))
            } else {
                val anchor = read.lastOrNull()?.key ?: ""
                anchors[anchor] = anchors[anchor].orEmpty() + id
                hiding++
            }
        }
        baseOrder = present
        baseText = read.mapNotNull { line -> line.id?.let { it to line.text } }.toMap().toMutableMap()
        shown = read.mapNotNull { it.id }.toSet()
        anchored = anchors
        if (hidden != hiding) hidden = hiding
        if (read != lines) {
            lines = read
            text = read.joinToString("\n") { it.text }
        }
        if (!loaded) loaded = true
        changed?.invoke()
    }

    private fun descendants(row: BlockRow): Int =
        row.children.blocks.orEmpty().sumOf { id -> 1 + (rows[id]?.let(::descendants) ?: 0) }

    private companion object {
        /** The props BlockNote gives a new paragraph, so the web editor shows one written here as its own. */
        val PARAGRAPH = mapOf("backgroundColor" to "default", "textColor" to "default", "textAlignment" to "left")
    }
}
