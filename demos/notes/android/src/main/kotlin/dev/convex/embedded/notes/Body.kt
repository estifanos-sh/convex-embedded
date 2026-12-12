package dev.convex.embedded.notes

import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import dev.convex.android.ConvexClient
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

/**
 * A page's body as its rows of blocks, each shown by its own text field and written by the block
 * functions (`demos/notes/convex/blocks.ts`): a keystroke is one `blocks:type` of its block, and
 * Enter, Backspace at a block's start, indenting, moving and formatting are each one intent the
 * deployment's handler carries out on the rows. A private space's block is sealed, and a handler
 * sees only its envelope (`docs/spec/fields/sealed.yaml, Blind`), so this device computes each of
 * its intents' values over the plaintext ([Content]) and writes them whole through the `blocks:sealed*`
 * mutations, which the client orders and keeps from their call; the head run decides between two
 * concurrent writes. The editor renders what the rows hold and keeps the cursor; it never places a
 * block itself.
 */
class Body(
    private val scope: CoroutineScope,
    private val client: ConvexClient,
    private val page: String,
    private val space: String,
    val private: Boolean,
    private val heading: Title,
) {
    /** A block where the list shows it: how deep, under which parent, and its number in a list. */
    data class Entry(val id: String, val parent: String?, val depth: Int, val number: Int)

    /** Where the cursor goes next: the block, and the selection in its text. */
    data class Focus(val id: String, val selection: TextRange)

    /** The slash menu: the block it was typed in, where its `/` stands, and what follows it. */
    data class Slash(val id: String, val start: Int, val query: String)

    var entries by mutableStateOf<List<Entry>>(emptyList())
        private set
    /** How much of the body the reads answered: nothing yet, a prefix of the blocks, or every page. */
    private enum class Loaded { None, Prefix, Whole }

    private var read by mutableStateOf(Loaded.None)
    val loaded: Boolean
        get() = read != Loaded.None

    /** Whether every page of the blocks answered, so the entries are the whole body. */
    val whole: Boolean
        get() = read == Loaded.Whole
    private var running by mutableIntStateOf(0)
    private var refused by mutableStateOf<Failure?>(null)

    /** Whether a keystroke or an intent is still being written. */
    val saving: Boolean
        get() = running > 0 || blocks.values.any { it.title.saving } || line?.writer?.saving == true

    /** Why the last write failed: an intent's, else a keystroke's. */
    val failure: Failure?
        get() = refused ?: blocks.values.firstNotNullOfOrNull { it.title.failure } ?: line?.writer?.failure
    var focus by mutableStateOf<Focus?>(null)
    var focused by mutableStateOf<String?>(null)

    /** The focused block whose type is changing: its field may be laid out anew and takes focus back. */
    var held by mutableStateOf<String?>(null)
    var slash by mutableStateOf<Slash?>(null)
    var dragging by mutableStateOf<String?>(null)
    val selected = mutableStateSetOf<String>()
    val collapsed = mutableStateSetOf<String>()
    var committed: ((Long) -> Unit)? = null

    /** How marks look: set by the editor from its theme. */
    var styles = Styles(Theme.light)
        set(next) {
            if (next == field) return
            field = next
            for (block in blocks.values) block.relay()
        }
    var changed: (() -> Unit)? = null

    private val blocks = HashMap<String, Block>()

    /** The id each block made here answers now, held until it answers another (or none). */
    private val made = HashMap<String, Live<String?>>()

    /** Each refiled block's first id, which the list keeps as its key so the block's item stays. */
    private val keys = HashMap<String, String>()

    /** The list's key for the block [id]: the id it was first shown under. */
    fun key(id: String): String = keys[id] ?: id

    private var copied: List<BlockRow> = emptyList()

    /** Every intent, run one after another in the order they were made, each block's edits among them. */
    private val serial = Mutex()
    private val outline = client.live<List<OrderRow>>(scope, "pages:outline", mapOf("id" to page))
    private val pages = client.pages<BlockRow>(scope, "pages:blocks", mapOf("id" to page), 64.0) { it.id }

    private val main = Handler(Looper.getMainLooper())

    /** Whether a read is queued behind the results the main thread is still handing out. */
    private var reading = false

    init {
        outline.changed = { answer() }
        pages.changed = { answer() }
    }

    /**
     * Reads the rows once the main thread has handed out every result of the change that reached
     * one: the client sends a change's results together, one subscription after another, so the
     * read sees the outline, the pages and each followed id at the same change.
     */
    private fun answer() {
        if (reading) return
        reading = true
        main.post {
            reading = false
            read()
        }
    }

    /** The read's failure, its message and code from the one read that failed. */
    private val readFailed: Live.State.Failed?
        get() = outline.state as? Live.State.Failed ?: pages.failed

    val readFailure: Failure?
        get() = readFailed?.failure

    /** The typed code the read failed with: `EMBEDDED_UNHELD` while a sealed block's key is not here. */
    val readCode: dev.convex.android.EmbeddedErrorCode?
        get() = readFailed?.code

    fun block(id: String): Block? = blocks[id]

    fun reopen() {
        outline.reopen()
        pages.reopen()
    }

    fun close() {
        outline.close()
        pages.close()
        for (live in made.values) live.close()
        made.clear()
    }

    suspend fun settle() {
        for (block in blocks.values) block.title.settle()
        line?.writer?.settle()
        serial.withLock {}
    }

    fun retry() {
        refused = null
        for (block in blocks.values) block.title.retry()
        line?.writer?.retry()
    }

    /** One block: its row as last read, and the field that shows and edits its text. */
    @Stable
    inner class Block(id: String) {
        /** The id the block is filed under: a block made here moves to its hosted id once its insert settles. */
        var id = id
        var row by mutableStateOf<BlockRow?>(null)
            private set
        val field = TextFieldState()

        /**
         * The block's text as written: each keystroke one `blocks:type` from what the field showed,
         * handed to the client as it is typed; a private block's one `blocks:sealedWrite` of the
         * value this device computed from it, handed over alike.
         */
        val title = Title(scope) { base, next -> keystroke(this@Block.id, base, next) }

        /**
         * The values this device wrote to the block while private, oldest first: each intent's value
         * is computed on the last one written here, held from its call until a read after it returned,
         * which the pages answer at or after it (docs/spec/mutations/settlement.yaml, Answered), so a
         * burst never builds on a row older than its own writes. A refused write leaves the list, so
         * the next builds on the last value not refused (`demos/notes/lib/written.ts`).
         */
        val written = ArrayList<Held>()

        /** What the field showed when the row was last laid into it: a row equal to it is not news. */
        private var shown: BlockRow.Rich? = null

        val type: String
            get() = row?.type ?: "paragraph"

        val text: Boolean
            get() = row?.line ?: true

        /** Enter splits the block (a code block keeps its newlines); every other keystroke is an edit. */
        val input = InputTransformation {
            val typed = asCharSequence()
            val newline = typed.indexOf('\n')
            if (newline >= 0 && type != "codeBlock") {
                replace(newline, newline + 1, "")
                for (at in asCharSequence().indices.reversed()) if (asCharSequence()[at] == '\n') replace(at, at + 1, " ")
                selection = TextRange(newline)
                val next = asCharSequence().toString()
                scope.launch(Dispatchers.Main) {
                    type(next)
                    val row = row ?: return@launch
                    enter(this@Block.id, row, newline, field.text.toString())
                }
                return@InputTransformation
            }
            val next = typed.toString()
            if (next == originalText.toString()) return@InputTransformation
            val cursor = selection.end
            scope.launch(Dispatchers.Main) {
                type(next)
                if (!shortcut(this@Block, next, cursor)) slashed(this@Block.id, next, cursor)
            }
        }

        init {
            title.committed = { since -> committed?.invoke(since) }
            // The pages hold the last write's answer once it resolves (docs/spec/mutations/settlement.yaml,
            // Answered), but [row] is only what the last read took, which can predate it: laying it would
            // move the caret back and write the next keystroke over an older text.
            title.settled = {
                again.add(this)
                answer()
            }
        }

        /** The field now shows [next]: written as the block's next edit. */
        fun type(next: String) {
            title.type(next)
        }

        /** The row as read: shown unless a keystroke is still to be written, the cursor kept on its character. */
        @OptIn(ExperimentalFoundationApi::class)
        fun read(next: BlockRow) {
            if (next != row) row = next
            // A keystroke the field holds and has yet to hand to its writer: the row is older than it.
            if (field.text.toString() != title.draft) return
            title.read(next.content.text)
            if (title.saving) return
            val rich = next.content
            if (rich == shown) return
            val first = shown == null
            shown = rich
            lay(rich)
            // The text a block opens with is not an edit: undone, it would empty the block.
            if (first) field.undoState.clearHistory()
        }

        /** Lays [rich] into the field: the text changed between the two, the selection mapped through it. */
        private fun lay(rich: BlockRow.Rich) {
            if (field.text.toString() == rich.text && laid(rich)) return
            field.edit {
                val was = asCharSequence().toString()
                val now = rich.text
                if (was != now) {
                    var prefix = 0
                    while (prefix < was.length && prefix < now.length && was[prefix] == now[prefix]) prefix++
                    var suffix = 0
                    while (suffix + prefix < was.length && suffix + prefix < now.length &&
                        was[was.length - 1 - suffix] == now[now.length - 1 - suffix]
                    ) {
                        suffix++
                    }
                    val map = { at: Int ->
                        when {
                            at <= prefix -> at
                            at >= was.length - suffix -> at + now.length - was.length
                            else -> now.length - suffix
                        }
                    }
                    val kept = selection
                    replace(prefix, was.length - suffix, now.substring(prefix, now.length - suffix))
                    selection = TextRange(map(kept.start), map(kept.end))
                }
                restyle(styles, rich)
            }
        }

        /** Whether the field already shows [rich]'s marks: its styles moved with the text as the marks did. */
        private fun laid(rich: BlockRow.Rich): Boolean {
            val current = field.textStyles.getSpanStyles(TextRange(0, field.text.length)).map { Triple(it.start, it.end, it.item) }
            return current.sortedBy { it.first } == styles.runs(rich)
        }

        /** Lays the row again in [styles], as a change of theme asks. */
        fun relay() {
            shown?.let(::lay)
        }
    }

    /**
     * One keystroke in the block [id]: one `blocks:type` from what its field showed; a private
     * block's one `blocks:sealedWrite` of the value this device computed from it.
     */
    private suspend fun keystroke(id: String, base: String?, next: String) {
        if (private) {
            val (args, release) = change(id) { it.copy(content = it.content.typed(base, next)) } ?: return
            var applied = false
            try {
                call<Unit?>("blocks:sealedWrite", args)
                applied = true
            } finally {
                release(applied)
            }
        } else {
            call<Unit?>("blocks:type", mapOf("id" to id, "text" to next) + (base?.let { mapOf("base" to it) } ?: emptyMap()))
        }
    }

    /**
     * Holds the id [id] answers until it answers another: a block made here is filed under its
     * minted id until its insert settles, and is refiled under its hosted id then. A minted id is
     * spelled with a `|`; a hosted one never changes.
     */
    private fun follow(id: String) {
        if ('|' !in id || id in made) return
        val live = client.live<String?>(scope, "pages:block", mapOf("id" to id))
        live.changed = { answer() }
        made[id] = live
    }

    /** The block [old] is now [new]: its field, the cursor in it and all the editor holds of it go with it. */
    private fun rename(old: String, new: String) {
        val block = blocks.remove(old) ?: return
        keys[new] = keys.remove(old) ?: old
        block.id = new
        blocks[new] = block
        if (focused == old) {
            focused = new
            if (focus == null) focus = Focus(new, block.field.selection)
        }
        focus?.let { if (it.id == old) focus = it.copy(id = new) }
        if (held == old) held = new
        if (selected.remove(old)) selected.add(new)
        if (collapsed.remove(old)) collapsed.add(new)
        slash?.let { if (it.id == old) slash = it.copy(id = new) }
        if (dragging == old) dragging = new
        line?.let { if (it.id == old) it.id = new }
    }

    /** A private block's value as this device wrote it, and whether its write is still to return. */
    class Held(val value: Plain, var running: Boolean)

    /** The private block [id]'s value: the latest this device wrote while it is held, else its row's. */
    private fun value(id: String): Plain? {
        val block = blocks[id] ?: return null
        return block.written.lastOrNull()?.value ?: block.row?.let { row ->
            Plain(row.type, Content(row.content.text, marks(row.content)), row.props.mapValues { it.value.plain() })
        }
    }

    /**
     * Holds [value] as the private block [id]'s; the returned release ends the hold its write takes,
     * applied or refused: an applied write drops every value before it, a refused one only its own.
     */
    private fun hold(id: String, value: Plain): (Boolean) -> Unit {
        val values = blocks[id]?.written ?: return {}
        val held = Held(value, true)
        values.add(held)
        return { applied ->
            val at = values.indexOf(held)
            if (at >= 0) {
                if (applied) {
                    held.running = false
                    values.subList(0, at).clear()
                } else {
                    values.removeAt(at)
                }
            }
        }
    }

    /**
     * The private block [created], which an intent of this device just made with [value]: its block
     * is kept from now, before a read lists its row, so a keystroke into it builds on that value.
     */
    private fun seed(created: String, value: Plain) {
        if (private) blocks.getOrPut(created) { Block(created) }.written.add(Held(value, false))
    }

    /** `blocks:sealedWrite`'s arguments for [edit] of the private block [id]'s value, held until the release. */
    private fun change(id: String, edit: (Plain) -> Plain): Pair<Map<String, Any?>, (Boolean) -> Unit>? {
        val value = edit(value(id) ?: return null)
        return mapOf("space" to space, "id" to id, "type" to value.type, "sealed" to value.sealed()) to hold(id, value)
    }

    /** Writes [edit] of the private block [id]'s value after the intents before it. */
    private suspend fun seal(id: String, edit: (Plain) -> Plain) {
        val (args, release) = change(id, edit) ?: return
        intent<Unit?>("blocks:sealedWrite", args, release)
    }

    private var taken: List<BlockRow> = emptyList()
    private val rows = HashMap<String, BlockRow>()
    private val again = HashSet<Block>()
    private var top: List<OrderRow>? = null
    private var order: List<String> = emptyList()

    /** Each block's children, by the order rows. */
    private var kids by mutableStateOf<Map<String, List<String>>>(emptyMap())

    /** The blocks under [id], in their order. */
    fun children(id: String): List<String> = kids[id].orEmpty()

    private class Frame(val ids: List<String>, val parent: String?, val depth: Int) {
        var at = 0
        var number = 0
    }

    /** Where the last walk stopped at the first block no page held; null when the next walk starts over. */
    private var frames: ArrayList<Frame>? = null
    private val seen = HashSet<String>()
    private val holes = HashSet<String>()

    /** The rows as the editor shows them, taken once both reads and the first page of blocks answered. */
    private fun read() {
        val orders = outline.value ?: return
        if (pages.broken) {
            changed?.invoke()
            return
        }
        if (pages.status == Pages.Status.LoadingFirstPage) return
        if (pages.status == Pages.Status.CanLoadMore) pages.loadMore()
        val results = pages.results
        var start = 0
        while (start < results.size && start < taken.size && results[start] === taken[start]) start++
        var end = 0
        while (end < results.size - start && end < taken.size - start && results[results.size - 1 - end] === taken[taken.size - 1 - end]) end++
        var reshaped = orders !== top
        var grown = false
        for (block in blocks.values) if (block.row != null && block.written.none { it.running }) block.written.clear()
        for ((id, live) in made.entries.toList()) {
            val now = (live.state as? Live.State.Ready)?.value
            if (live.state !is Live.State.Ready || now == id) continue
            live.close()
            made.remove(id)
            if (now != null) rename(id, now)
            reshaped = true
        }
        val arrived = HashSet<String>()
        for (at in start until results.size - end) arrived.add(results[at].id)
        for (at in start until taken.size - end) {
            val id = taken[at].id
            if (id in arrived) continue
            rows.remove(id)
            blocks.remove(id)
            selected.remove(id)
            reshaped = true
        }
        for (at in start until results.size - end) {
            val row = results[at]
            val was = rows.put(row.id, row)
            if (row.id in holes || (row.id in seen && (was == null || was.type != row.type || was.props["start"] != row.props["start"]))) reshaped = true
            if (was == null) grown = true
            val block = blocks.getOrPut(row.id) { Block(row.id) }
            block.read(row)
            again.remove(block)
        }
        for (block in again) block.row?.let(block::read)
        again.clear()
        taken = results
        if (orders !== top) {
            top = orders
            order = orders.firstOrNull { it.parent == null }?.blocks.orEmpty()
            kids = orders.mapNotNull { row -> row.parent?.let { it to row.blocks } }.toMap()
        }
        val first = read == Loaded.None
        if (pages.status == Pages.Status.Exhausted && !whole) {
            read = Loaded.Whole
            grown = true
        }
        if (reshaped || first) frames = null
        if (frames == null || grown) lay()
        relead()
        if (read == Loaded.None) read = Loaded.Prefix
        changed?.invoke()
    }

    /** The entries the rows spell, until every page answered the outline's prefix (`docs/spec/principles.yaml, Deterministic`). */
    private fun lay() {
        if (top == null) return
        val resumed = frames
        val walk = resumed ?: arrayListOf(Frame(order, null, 0))
        val next = ArrayList<Entry>()
        val last = if (resumed != null) null else entries.lastOrNull { it.id in rows }?.id
        if (resumed == null) {
            seen.clear()
            holes.clear()
        }
        var passed = resumed != null || last == null
        var missing = -1
        while (walk.isNotEmpty()) {
            val frame = walk.last()
            if (frame.at == frame.ids.size) {
                walk.removeAt(walk.size - 1)
                continue
            }
            val id = frame.ids[frame.at]
            val row = rows[id]
            if (row == null) {
                if (!whole) {
                    if (missing < 0) missing = next.size
                    if (passed) break
                    holes.add(id)
                }
                frame.at++
                continue
            }
            frame.at++
            if (!seen.add(id)) continue
            if (id == last) passed = true
            frame.number = if (row.type == "numberedListItem") {
                if (frame.number == 0) (row.props["start"] as? JsonPrimitive)?.doubleOrNull?.toInt() ?: 1 else frame.number + 1
            } else {
                0
            }
            next.add(Entry(id, frame.parent, frame.depth, frame.number))
            if (id !in collapsed) walk.add(Frame(children(id), id, frame.depth + 1))
        }
        frames = walk
        if (resumed != null) {
            if (next.isNotEmpty()) entries = entries + next
            return
        }
        if (!passed && missing >= 0) {
            next.subList(missing, next.size).clear()
            frames = null
        }
        if (next != entries) entries = next
    }

    fun toggle(id: String) {
        if (!collapsed.remove(id)) collapsed.add(id)
        frames = null
        lay()
    }

    private fun index(id: String): Int = entries.indexOfFirst { it.id == id }

    /** The block before [id] in the list that shows text, and the one after it. */
    fun previous(id: String): Block? = entries.subList(0, maxOf(0, index(id))).asReversed().firstNotNullOfOrNull { blocks[it.id]?.takeIf { block -> block.text } }

    fun following(id: String): Block? = entries.drop(index(id) + 1).firstNotNullOfOrNull { blocks[it.id]?.takeIf { block -> block.text } }

    fun entry(id: String): Entry? = entries.getOrNull(index(id))

    /** Enter at [at] of [text], the block [id]'s text as its field showed it: an empty list item leaves its list, anything else splits there. */
    private suspend fun enter(id: String, row: BlockRow, at: Int, text: String) {
        if (text.isEmpty() && row.type in LISTS) {
            if ((entry(id)?.depth ?: 0) > 0) return outdent(id)
            return set(id, "paragraph", emptyMap())
        }
        val (type, props) = next(row)
        if (private) {
            val value = value(id) ?: return
            val (head, tail) = value.content.cut(at, text)
            val kept = value.copy(content = head)
            val made = Plain(type, tail, props)
            val created = intent<String>(
                "blocks:sealedSplit",
                mapOf("space" to space, "id" to id, "type" to type, "head" to kept.sealed(), "tail" to made.sealed()),
                hold(id, kept),
            ) ?: return
            seed(created, made)
            focus = Focus(created, TextRange(0))
            return
        }
        val cut = text.codePointCount(0, minOf(at, text.length))
        val rest = marks(row.content).filter { it.to > cut }.map { it.copy(from = maxOf(it.from, cut) - cut, to = it.to - cut) }
        val args = mapOf("id" to id, "at" to at.toDouble(), "next" to mapOf("type" to type, "props" to props), "base" to text)
        val created = intent<String>("blocks:split", args) ?: return
        focus = Focus(created, TextRange(0))
        if (rest.isNotEmpty()) edit(created, text.substring(minOf(at, text.length)), rest)
    }

    /** A shared block's whole rich text: the one place this editor sends marks (`blocks:split`'s rest, a paste). */
    private suspend fun edit(id: String, text: String, marks: List<Mark>) {
        intent<Unit?>("blocks:edit", mapOf("id" to id, "content" to Content(text, marks).wire()))
    }

    /** What Enter makes after [row], its type and props: a list continues its list, anything else is followed by a paragraph. */
    private fun next(row: BlockRow): Pair<String, Map<String, Any?>> =
        if (row.type in LISTS) {
            row.type to (row.props.mapValues { it.value.plain() } + if (row.type == "checkListItem") mapOf("checked" to false) else emptyMap())
        } else {
            "paragraph" to PARAGRAPH
        }

    /** Backspace at a block's start: a block other than a paragraph becomes one, a paragraph joins the one before. */
    fun backspace(block: Block) {
        val row = block.row ?: return
        scope.launch {
            if (row.type != "paragraph") return@launch set(block.id, "paragraph", emptyMap())
            val into = previous(block.id) ?: return@launch
            val lead = line?.takeIf { leads(into.id) }
            val at = lead?.writer?.draft?.length ?: into.field.text.length
            if (private) {
                val target = value(into.id) ?: return@launch
                val joined = target.copy(content = target.content.joined((value(block.id) ?: return@launch).content))
                intent<Unit?>(
                    "blocks:sealedMerge",
                    mapOf("space" to space, "id" to block.id, "into" to into.id, "sealed" to joined.sealed()),
                    hold(into.id, joined),
                )
            } else {
                intent<Unit?>("blocks:merge", mapOf("id" to block.id, "into" to into.id))
            }
            if (lead != null) leading = TextRange(heading.draft.length + 1 + at) else focus = Focus(into.id, TextRange(at))
        }
    }

    fun indent(id: String) {
        scope.launch { intent<Boolean>("blocks:indent", mapOf("id" to id)) }
    }

    fun outdentLater(id: String) {
        scope.launch { outdent(id) }
    }

    private suspend fun outdent(id: String) {
        intent<Boolean>("blocks:outdent", mapOf("id" to id))
    }

    /** Sets [key] to [value] over the field's selection, or clears it there when it is already set throughout. */
    fun mark(block: Block, key: String, value: Any?) {
        val selection = block.field.selection
        if (selection.collapsed) return
        val clear = marked(block, key, selection)
        val set: JsonElement? = when {
            clear || value == null -> null
            value is Boolean -> JsonPrimitive(value)
            value is String -> JsonPrimitive(value)
            else -> return
        }
        val base = block.field.text.toString()
        if (private) {
            val (args, release) = change(block.id) { it.copy(content = it.content.marked(base, selection.min, selection.max, key, set)) } ?: return
            scope.launch { intent<Unit?>("blocks:sealedWrite", args, release) }
            return
        }
        val args = mapOf(
            "id" to block.id,
            "base" to base,
            "from" to selection.min.toDouble(),
            "to" to selection.max.toDouble(),
            "key" to key,
            "value" to set?.plain(),
        )
        scope.launch { intent<Unit?>("blocks:mark", args) }
    }

    /** Whether [key] covers every character of [selection] in the block's row. */
    fun marked(block: Block, key: String, selection: TextRange): Boolean {
        val row = block.row ?: return false
        val text = row.content.text
        val covered = BooleanArray(selection.length)
        for (mark in marks(row.content)) {
            if (mark.key != key) continue
            val from = utf16(text, mark.from)
            val to = utf16(text, mark.to)
            for (at in maxOf(from, selection.min) until minOf(to, selection.max)) covered[at - selection.min] = true
        }
        return covered.isNotEmpty() && covered.all { it }
    }

    fun set(id: String, type: String, props: Map<String, Any?>) {
        scope.launch { setNow(id, type, props) }
    }

    private suspend fun setNow(id: String, type: String, props: Map<String, Any?>) {
        val row = blocks[id]?.row ?: return
        val kept = row.props.mapValues { it.value.plain() }.filterKeys { it in SHARED }
        if (focused == id) held = id
        val next = defaults(type) + kept + props
        if (private) seal(id) { Plain(type, it.content, next) } else intent<Unit?>("blocks:set", mapOf("id" to id, "type" to type, "props" to next))
    }

    fun check(id: String) {
        val row = blocks[id]?.row ?: return
        val checked = (row.props["checked"] as? JsonPrimitive)?.booleanOrNull ?: false
        set(id, row.type, mapOf("checked" to !checked))
    }

    /** A slash typed at the start of block [id]'s text or after a space opens the menu; anything else closes it. */
    private fun slashed(id: String, text: String, cursor: Int) {
        val before = text.substring(0, minOf(cursor, text.length))
        val start = before.lastIndexOf('/')
        val query = if (start >= 0) before.substring(start + 1) else null
        slash = if (query != null && (start == 0 || before[start - 1].isWhitespace()) && query.none { it.isWhitespace() }) {
            Slash(id, start, query)
        } else {
            null
        }
    }

    /**
     * A markdown shortcut typed at the start of a paragraph (`# `, `- `, `1. `, `[] `, `> `, three
     * backticks): the block becomes its kind, the deployment taking the prefix off its text.
     */
    private fun shortcut(block: Block, text: String, cursor: Int): Boolean {
        if (block.type == "codeBlock") return false
        val prefix = text.substring(0, minOf(cursor, text.length))
        val kind = SHORTCUTS[prefix] ?: return false
        slash = null
        // The field drops the prefix now, so keystrokes typed before the convert lands diff against the stripped text.
        block.field.edit { replace(0, prefix.length, "") }
        block.type(block.field.text.toString())
        scope.launch { convert(block.id, kind.first, kind.second, prefix) }
        return true
    }

    private suspend fun convert(id: String, type: String, props: Map<String, Any?>, strip: String) {
        val row = blocks[id]?.row ?: return
        val kept = row.props.mapValues { it.value.plain() }.filterKeys { it in SHARED }
        if (focused == id) held = id
        val next = defaults(type) + kept + props
        if (private) {
            seal(id) { Plain(type, it.content.stripped(strip), next) }
        } else {
            intent<Unit?>("blocks:convert", mapOf("id" to id, "type" to type, "props" to next, "strip" to strip))
        }
    }

    /** The slash menu's choice: the block becomes [type], the `/` and what follows it leaving its text. */
    fun choose(type: String, props: Map<String, Any?>) {
        val open = slash ?: return
        slash = null
        if (leads(open.id)) return chooseLead(open, type, props)
        val block = blocks[open.id] ?: return
        val typed = block.field.text.toString()
        val end = minOf(block.field.selection.end, typed.length)
        val strip = if (open.start < end) typed.substring(open.start, end) else ""
        // A command typed mid-line takes the space that set it off with it.
        val from = if (open.start > 0 && typed[open.start - 1] == ' ') open.start - 1 else open.start
        if (type == "divider") {
            if (strip.isNotEmpty()) {
                block.field.edit { replace(from, end, "") }
                block.type(block.field.text.toString())
            }
            scope.launch {
                intent<String>("blocks:insert", insert(block.id, "divider", emptyMap(), ""))
                focus = Focus(block.id, TextRange(from))
            }
            return
        }
        if (open.start == 0) {
            scope.launch { convert(block.id, type, props, strip) }
            return
        }
        if (strip.isNotEmpty()) {
            block.field.edit { replace(from, end, "") }
            block.type(block.field.text.toString())
        }
        set(block.id, type, props)
    }

    /**
     * The slash menu's choice on [lead]'s second line, the head [open] names: as in a block, the
     * command leaves the line's text (a convert at its start strips it), and a kind other than a
     * paragraph takes the head out of [lead], the caret following it into the list.
     */
    private fun chooseLead(open: Slash, type: String, props: Map<String, Any?>) {
        val text = lead.text.toString()
        val start = text.indexOf('\n') + 1
        val end = minOf(lead.selection.end, text.length)
        val from = start + open.start
        val strip = if (from < end) text.substring(from, end) else ""
        val converts = open.start == 0 && type != "divider"
        // A command typed mid-line takes the space that set it off with it.
        val cut = if (open.start > 0 && text[from - 1] == ' ') from - 1 else from
        if (!converts && strip.isNotEmpty()) typeLead(text.removeRange(cut, end), cut)
        scope.launch {
            if (type == "divider") {
                intent<String>("blocks:insert", insert(open.id, "divider", emptyMap(), ""))
                return@launch
            }
            if (converts) convert(open.id, type, props, strip) else setNow(open.id, type, props)
            if (type != "paragraph") focus = Focus(open.id, TextRange(cut - start))
        }
    }

    /** A block inserted after [after], beside it under the same parent. */
    private fun insert(after: String, type: String, props: Map<String, Any?>, text: String): Map<String, Any?> =
        inserted(entry(after)?.parent, after, type, defaults(type) + props, text)

    /**
     * `blocks:insert`'s arguments for a block of [type] under [parent] after [after]: a shared
     * block's text and props plain, a private one's sealed by the call.
     */
    private fun inserted(
        parent: String?,
        after: String?,
        type: String,
        props: Map<String, Any?>,
        text: String,
        marks: List<Mark> = emptyList(),
    ): Map<String, Any?> {
        val place = mapOf("space" to space, "page" to page, "parent" to parent, "after" to after, "type" to type)
        return if (private) {
            place + mapOf("props" to emptyMap<String, Any?>(), "text" to "", "sealed" to Plain(type, Content(text, marks), props).sealed())
        } else {
            place + mapOf("props" to props, "text" to text)
        }
    }

    /**
     * Adds a block of [type] at the end of the body, where a tap below the last block or the pen
     * writes; an empty paragraph already last takes the cursor, turned into [type].
     */
    fun append(type: String = "paragraph") {
        if (!whole) return
        val last = entries.lastOrNull { it.parent == null }
        val tail = last?.let { blocks[it.id] }
        if (tail != null && tail.text && tail.type == "paragraph" && tail.field.text.isEmpty()) {
            if (type != "paragraph") set(tail.id, type, emptyMap())
            focus = Focus(tail.id, TextRange(0))
            return
        }
        val props = defaults(type)
        scope.launch {
            val created = intent<String>("blocks:insert", inserted(null, last?.id, type, props, "")) ?: return@launch
            seed(created, Plain(type, Content("", emptyList()), props))
            focus = Focus(created, TextRange(0))
        }
    }

    /**
     * Moves [id], with every block under it, to where it was dropped between [above] and [below]:
     * the first child of [above] when [above]'s children follow it, else just after [above] beside
     * it, or first when nothing is above. A drop inside its own children moves nothing.
     */
    fun move(id: String, above: Entry?, below: Entry?) {
        val (parent, after) = if (above != null && below?.parent == above.id) above.id to null else above?.parent to above?.id
        if (after == id) return
        var up = parent
        while (up != null) {
            if (up == id) return
            up = entry(up)?.parent
        }
        scope.launch { intent<Unit?>("blocks:move", mapOf("id" to id, "parent" to parent, "after" to after)) }
    }

    fun select(id: String) {
        if (!selected.remove(id)) selected.add(id)
    }

    /** Shift and an arrow: the selection grows from the block with the cursor to the next one that way. */
    fun extend(id: String, down: Boolean) {
        selected.add(id)
        val at = index(id) + if (down) 1 else -1
        entries.getOrNull(at)?.let { selected.add(it.id) }
    }

    /** The selected blocks in the list's order, each without those under a selected parent. */
    private val chosen: List<String>
        get() = entries.filter { it.id in selected && generateSequence(it.parent) { parent -> entry(parent)?.parent }.none { parent -> parent in selected } }.map { it.id }

    fun copy(): String {
        copied = chosen.mapNotNull { blocks[it]?.row }
        return copied.joinToString("\n") { it.content.text }
    }

    fun remove() {
        val ids = chosen
        selected.clear()
        if (ids.isNotEmpty()) scope.launch { intent<Unit?>("blocks:remove", mapOf("ids" to ids)) }
    }

    fun turn(type: String, props: Map<String, Any?>) {
        val ids = chosen
        scope.launch { for (id in ids) setNow(id, type, props) }
    }

    /** Pastes what was copied after [after] (the end of the body when it is null), each block with its marks. */
    fun paste(after: String?, plain: String?) {
        val rows = copied.takeIf { it.isNotEmpty() && it.joinToString("\n") { row -> row.content.text } == plain }
            ?: plain?.split("\n")?.map { line -> BlockRow("", "paragraph", plainContent = BlockRow.Rich(line, emptyList())) }
            ?: return
        scope.launch {
            var previous = after ?: entries.lastOrNull { it.parent == null }?.id
            val parent = previous?.let { entry(it)?.parent }
            for (row in rows) {
                val marked = marks(row.content)
                val created = intent<String>(
                    "blocks:insert",
                    inserted(parent, previous, row.type, row.props.mapValues { it.value.plain() }, row.content.text, marked),
                ) ?: return@launch
                if (marked.isNotEmpty() && !private) edit(created, row.content.text, marked)
                previous = created
            }
        }
    }

    private fun token(url: String): String? = url.substringAfter(FILES, missingDelimiterValue = "").takeIf { url.contains(FILES) }

    /** The address [url] names, as the watch of a device file's token answers it, else [url] itself; an error leaves the last. */
    fun resolve(url: String): Flow<String?> {
        val token = token(url)
        val addresses: Flow<String?> = if (token == null) {
            flowOf(url)
        } else {
            flow {
                client.subscribe<String?>("files:resolve", mapOf("token" to Uri.decode(token)))
                    .collect { result -> result.onSuccess { emit(it) } }
            }
        }
        return addresses.map { it?.replace(LOOPBACK, "$1://10.0.2.2")?.takeIf { address -> address.isNotEmpty() } }
    }

    /**
     * An image being stored on the device: shown at once from the picked file where it will stand,
     * its failure kept on it, never dropped, until a retry stores it.
     */
    @Stable
    inner class Upload(
        val after: String?,
        val parent: String?,
        val preview: ImageBitmap,
        val name: String,
        val contentType: String,
        private val bytes: ByteArray,
    ) {
        val token: String = UUID.randomUUID().toString()
        var failure by mutableStateOf<Failure?>(null)
            private set

        /**
         * Stores the bytes with `ctx.storage` and places the image block in one local action
         * (`local/attachments:image`), offline included: the device uploads the file before the
         * block's replay reaches the deployment.
         */
        fun store() {
            failure = null
            previews[FILES + Uri.encode(token)] = preview
            scope.launch {
                val started = SystemClock.elapsedRealtimeNanos()
                try {
                    client.action<String>(
                        "local/attachments:image",
                        mapOf(
                            "bytes" to bytes,
                            "contentType" to contentType,
                            "space" to space,
                            "page" to page,
                            "name" to name,
                            "token" to token,
                            "parent" to parent,
                            "after" to after,
                            "width" to preview.width.toDouble(),
                            "height" to preview.height.toDouble(),
                        ),
                    )
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    failure = explain(error)
                    return@launch
                }
                committed?.invoke(started)
                uploads.remove(this@Upload)
            }
        }
    }

    /** Images being stored, each shown after the block it follows. */
    val uploads = mutableStateListOf<Upload>()

    /** The picked images this device stored, by the address their blocks name, shown before storage answers. */
    val previews = HashMap<String, ImageBitmap>()

    /** Stores the picked image after the block with the cursor (the end of the body when none has it). */
    fun image(bytes: ByteArray, preview: ImageBitmap, name: String, contentType: String) {
        val at = focused?.let(::entry) ?: entries.lastOrNull { it.parent == null }
        val upload = Upload(at?.id, at?.parent, preview, name, contentType, bytes)
        uploads.add(upload)
        upload.store()
    }

    /**
     * The page's title and its head, the first top-level block when it is a paragraph, as one
     * field, as Apple Notes shows a note's first line as its title: the first line is the title
     * ([heading]), the second the head's text, written by [line]. Enter in the title opens a line
     * in this same field and never moves the caret to another, whose focus would make the
     * keyboard drop a key in flight; the head is not shown again among the blocks.
     */
    val lead = TextFieldState()

    /** Where the caret goes in [lead]: set by an intent that ends in the head, taken by the field. */
    var leading by mutableStateOf<TextRange?>(null)

    /**
     * The head [lead] shows on its second line, and the writer of its keystrokes: an existing
     * block's at once, a block inserted by Enter in the title once its insert answers its id, each
     * keystroke still its own write, made in the order typed.
     */
    private inner class Line(val made: CompletableDeferred<String>, var id: String?) {
        /** Whether the rows named it the head: until then a block Enter in the title inserted is still on its way. */
        var landed = false
        /**
         * Each keystroke goes to the id the rows hold now: a private block's value is read by it
         * (`value`), and a block made here is refiled from its minted id once its insert settles.
         */
        val writer = Title(scope) { base, next -> keystroke(this@Line.id ?: made.await().let { this@Line.id ?: it }, base, next) }

        init {
            writer.committed = { since -> committed?.invoke(since) }
            writer.settled = { answer() }
        }
    }

    private var line by mutableStateOf<Line?>(null)

    /** What [lead] showed after the last edit its writers took: a field ahead of it holds an edit still on its way. */
    private var shown = ""

    /** Whether the block [id] is the head [lead] shows. */
    fun leads(id: String): Boolean = line?.id?.let { key(it) == key(id) } == true

    /** The title was read anew: [lead] shows it. */
    fun titled() = relead()

    /** The head the rows name, kept while a block Enter in the title inserted is still to be read, and [lead] laid from both. */
    private fun relead() {
        val first = order.firstOrNull()?.takeIf { id -> rows[id]?.let { it.type == "paragraph" && it.line } == true }
        val current = line
        val id = current?.id
        val waiting = current != null && !current.made.isCancelled && !current.landed &&
            (id == null || id !in rows || order.none { key(it) == key(id) })
        if (!waiting) {
            if (current != null && id != null && first != null && key(id) == key(first)) {
                current.id = first
                current.landed = true
                current.writer.read(rows[first]?.content?.text.orEmpty())
            } else {
                line = first?.let { head ->
                    Line(CompletableDeferred(head), head).also {
                        it.landed = true
                        it.writer.read(rows[head]?.content?.text.orEmpty())
                    }
                }
            }
        }
        if (lead.text.toString() != shown) return
        val next = heading.draft + (line?.let { "\n" + it.writer.draft } ?: "")
        if (next == shown) return
        lead.edit {
            val was = asCharSequence().toString()
            var prefix = 0
            while (prefix < was.length && prefix < next.length && was[prefix] == next[prefix]) prefix++
            var suffix = 0
            while (suffix + prefix < was.length && suffix + prefix < next.length && was[was.length - 1 - suffix] == next[next.length - 1 - suffix]) suffix++
            val map = { at: Int ->
                when {
                    at <= prefix -> at
                    at >= was.length - suffix -> at + next.length - was.length
                    else -> next.length - suffix
                }
            }
            val kept = selection
            replace(prefix, was.length - suffix, next.substring(prefix, next.length - suffix))
            selection = TextRange(map(kept.start), map(kept.end))
        }
        shown = next
    }

    /**
     * Each edit of [lead], read against what it showed before ([Edit]): the title's text a
     * keystroke of the title, the second line's one of the head; a new line in the title new
     * blocks at the top, the first of them the head; a new line in the head its split, the caret
     * then in the block it made; the title's line break removed the head joined onto the title,
     * as Apple Notes joins the line under a title. The field keeps the title and the head alone.
     */
    val leadInput = InputTransformation {
        val was = originalText.toString()
        val now = asCharSequence().toString()
        if (now == was) return@InputTransformation
        val edit = Edit.of(was, now, selection.end)
        val shape = shape(was, now, edit)
        if (shape.text != now) {
            replace(0, length, shape.text)
            selection = TextRange(minOf(shape.caret ?: selection.end, shape.text.length))
        }
        val text = shape.text
        scope.launch(Dispatchers.Main) {
            shape.apply()
            shown = text
        }
    }

    /** Types [next] into [lead], the caret then at [cursor], as its input would, for a drill. */
    fun typeLead(next: String, cursor: Int) {
        val was = lead.text.toString()
        if (next == was) return
        val shape = shape(was, next, Edit.of(was, next, cursor))
        lead.edit {
            replace(0, length, shape.text)
            selection = TextRange(minOf(shape.caret ?: cursor, shape.text.length))
        }
        shape.apply()
        shown = shape.text
    }

    /** One edit of a text: [from] to [to] of what it was, replaced by [inserted]. */
    private data class Edit(val from: Int, val to: Int, val inserted: String) {
        companion object {
            /**
             * The edit from [was] to [now]: placed where the caret ([cursor]) ends it when that
             * spells it, else between their shared ends, which cannot tell a key typed beside a
             * run of the same characters from one typed inside it.
             */
            fun of(was: String, now: String, cursor: Int): Edit {
                val grown = now.length - was.length
                if (grown > 0 && cursor in grown..now.length && was == now.removeRange(cursor - grown, cursor)) {
                    return Edit(cursor - grown, cursor - grown, now.substring(cursor - grown, cursor))
                }
                if (grown < 0 && cursor in 0..now.length && cursor - grown <= was.length && now == was.removeRange(cursor, cursor - grown)) {
                    return Edit(cursor, cursor - grown, "")
                }
                var prefix = 0
                while (prefix < was.length && prefix < now.length && was[prefix] == now[prefix]) prefix++
                var suffix = 0
                while (suffix + prefix < was.length && suffix + prefix < now.length && was[was.length - 1 - suffix] == now[now.length - 1 - suffix]) suffix++
                return Edit(prefix, was.length - suffix, now.substring(prefix, now.length - suffix))
            }
        }
    }

    /** What an edit of [lead] leaves in it, the caret when it moves, and the writes it makes. */
    private class Shape(val text: String, val caret: Int?, val apply: () -> Unit)

    private fun shape(was: String, now: String, edit: Edit): Shape {
        val brk = was.indexOf('\n')
        val end = if (brk < 0) was.length else brk
        val grown = now.length - was.length
        if (brk >= 0 && edit.from <= brk && edit.to > brk) {
            val joined = now.replace('\n', ' ')
            return Shape(joined, edit.from + edit.inserted.length) { join(joined) }
        }
        if (edit.to <= end && '\n' in edit.inserted) {
            val lines = now.substring(0, end + grown).split('\n')
            val title = lines.first()
            val opened = lines.drop(1)
            val text = title + "\n" + opened.first()
            return Shape(text, if (opened.size == 1) title.length + 1 + (edit.from + edit.inserted.length - title.length - 1).coerceIn(0, opened.first().length) else text.length) {
                open(title, opened)
            }
        }
        if (edit.to <= end) {
            return Shape(now, null) { heading.type(now.substring(0, end + grown)) }
        }
        val start = brk + 1
        val typed = now.substring(start)
        if ('\n' in edit.inserted) {
            val base = was.substring(start)
            val at = edit.from - start
            val kept = typed.substringBefore('\n')
            if (edit.inserted == "\n" && edit.from == edit.to) {
                return Shape(now.substring(0, start) + kept, now.substring(0, start).length + kept.length) { split(base, at, kept) }
            }
            val rest = typed.split('\n').drop(1)
            return Shape(now.substring(0, start) + kept, null) {
                line?.writer?.type(kept)
                after(rest)
            }
        }
        val cursor = edit.from - start + edit.inserted.length
        return Shape(now, null) {
            line?.writer?.type(typed)
            line?.id?.let { slashed(it, typed, cursor) }
        }
    }

    /** The head joined onto the title: its children move to the top level after it, and it leaves the page. */
    private fun join(title: String) {
        heading.type(title)
        val gone = line ?: return
        line = null
        scope.launch {
            val id = named(gone.made.await())
            gone.writer.settle()
            for (child in children(id).asReversed()) outdent(child)
            intent<Unit?>("blocks:remove", mapOf("ids" to listOf(id)))
        }
    }

    /** New lines typed in the title: the title keeps the first, each other is a new block at the top, the first of them the head. */
    private fun open(title: String, opened: List<String>) {
        heading.type(title)
        val made = CompletableDeferred<String>()
        val fresh = Line(made, null)
        fresh.writer.read(opened.first())
        line = fresh
        scope.launch(start = CoroutineStart.UNDISPATCHED) {
            var after: String? = null
            for ((index, text) in opened.withIndex()) {
                running++
                val created = try {
                    call<String>("blocks:insert", inserted(null, after, "paragraph", PARAGRAPH, text)).also { follow(it) }
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    refused = explain(error)
                    made.completeExceptionally(error)
                    if (line === fresh) line = null
                    answer()
                    return@launch
                } finally {
                    running--
                }
                seed(created, Plain("paragraph", Content(text, emptyList()), PARAGRAPH))
                if (index == 0) {
                    fresh.id = created
                    made.complete(created)
                }
                after = created
            }
            if (opened.size > 1) after?.let { focus = Focus(it, TextRange(opened.last().length)) }
        }
    }

    /** Enter at [at] of the head's text [base]: it keeps [kept], a new block after it the rest, the caret there. */
    private fun split(base: String, at: Int, kept: String) {
        val old = line ?: return
        val fresh = Line(old.made, old.id)
        fresh.landed = old.landed
        fresh.writer.read(kept)
        line = fresh
        scope.launch {
            val id = named(old.made.await())
            old.writer.settle()
            val row = rows[id] ?: return@launch
            enter(id, row, at, base)
        }
    }

    /** The id the rows hold for the block minted as [id]: a refiled block keeps its minted id as its key. */
    private fun named(id: String): String = rows.keys.firstOrNull { key(it) == key(id) } ?: id

    /** Lines pasted into the head after its first: each a new block after it, in order. */
    private fun after(rest: List<String>) {
        val head = line ?: return
        scope.launch {
            var previous = head.made.await()
            for (text in rest) previous = intent<String>("blocks:insert", inserted(null, previous, "paragraph", PARAGRAPH, text)) ?: return@launch
            focus = Focus(previous, TextRange(rest.last().length))
        }
    }

    /**
     * Runs the intent [name] after every keystroke and intent before it, the failure shown if it
     * fails; [release] ends the hold of the private value it writes, told whether it applied.
     */
    private suspend inline fun <reified T> intent(name: String, args: Map<String, Any?>, noinline release: ((Boolean) -> Unit)? = null): T? {
        var applied = false
        try {
            for (block in blocks.values) block.title.settle()
            line?.writer?.settle()
            running++
            val started = SystemClock.elapsedRealtimeNanos()
            return try {
                serial.withLock { call<T>(name, args) }.also {
                    applied = true
                    committed?.invoke(started)
                    if (it is String) follow(it)
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                refused = explain(error)
                null
            } finally {
                running--
            }
        } finally {
            release?.invoke(applied)
        }
    }

    private suspend inline fun <reified T> call(name: String, args: Map<String, Any?>): T {
        // Encoding the arguments to count their bytes is a log line's work: off the main thread,
        // which an undispatched keystroke's write runs on up to its first suspension.
        scope.launch(Dispatchers.Default) { Perf.bytes(name, args) }
        return if (name.startsWith("local/")) client.action<T>(name, args) else client.mutation<T>(name, args)
    }

    companion object {
        /** The props BlockNote gives a new paragraph, so the web editor shows one written here as its own. */
        val PARAGRAPH: Map<String, Any?> = mapOf("backgroundColor" to "default", "textColor" to "default", "textAlignment" to "left")

        private const val FILES = "/__convex_embedded/file/"

        /** The host's loopback, which the emulator reaches at 10.0.2.2. */
        private val LOOPBACK = Regex("^(https?)://(127\\.0\\.0\\.1|localhost)(?=[:/]|$)")

        /** The markdown a paragraph's start turns into a kind of block, BlockNote's own shortcuts. */
        private val SHORTCUTS: Map<String, Pair<String, Map<String, Any?>>> = mapOf(
            "# " to ("heading" to mapOf("level" to 1.0)),
            "## " to ("heading" to mapOf("level" to 2.0)),
            "### " to ("heading" to mapOf("level" to 3.0)),
            "- " to ("bulletListItem" to emptyMap()),
            "* " to ("bulletListItem" to emptyMap()),
            "1. " to ("numberedListItem" to emptyMap()),
            "[] " to ("checkListItem" to emptyMap()),
            "[ ] " to ("checkListItem" to emptyMap()),
            "[x] " to ("checkListItem" to mapOf("checked" to true)),
            "> " to ("quote" to emptyMap()),
            "```" to ("codeBlock" to emptyMap()),
        )

        val LISTS = setOf("bulletListItem", "numberedListItem", "checkListItem", "toggleListItem")

        /** The props every block keeps when its type changes. */
        private val SHARED = setOf("backgroundColor", "textColor")

        /** The props BlockNote gives a new block of [type]. */
        fun defaults(type: String): Map<String, Any?> =
            when (type) {
                "heading" -> PARAGRAPH + mapOf("level" to 1.0, "isToggleable" to false)
                "checkListItem" -> PARAGRAPH + ("checked" to false)
                "quote" -> mapOf("backgroundColor" to "default", "textColor" to "default")
                "codeBlock" -> mapOf("language" to "text")
                "divider" -> emptyMap()
                else -> PARAGRAPH
            }
    }
}

/** A mark of a row's rich text, its offsets in Unicode scalars as the engine counts them. */
data class Mark(val from: Int, val to: Int, val key: String, val value: JsonElement)

fun marks(rich: BlockRow.Rich): List<Mark> =
    rich.marks.mapNotNull { mark ->
        val fields = mark as? JsonObject ?: return@mapNotNull null
        val from = (fields["from"] as? JsonPrimitive)?.doubleOrNull?.toInt() ?: return@mapNotNull null
        val to = (fields["to"] as? JsonPrimitive)?.doubleOrNull?.toInt() ?: return@mapNotNull null
        val key = (fields["key"] as? JsonPrimitive)?.content ?: return@mapNotNull null
        Mark(from, to, key, fields["value"] ?: JsonPrimitive(true))
    }

/** The UTF-16 offset of the scalar [scalar] in [text], clamped to its end. */
fun utf16(text: String, scalar: Int): Int =
    if (scalar <= 0) 0 else runCatching { text.offsetByCodePoints(0, scalar) }.getOrDefault(text.length)
