package dev.convex.embedded.notes

import android.net.Uri
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.Stable
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.text.TextRange
import sh.estifanos.convex.embedded.ConvexClient
import sh.estifanos.convex.embedded.EmbeddedErrorCode
import sh.estifanos.convex.embedded.OptimisticLocalStore
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

sealed interface BodyPhase {
    data object Asked : BodyPhase

    data class Failed(val failure: Failure, val code: EmbeddedErrorCode?) : BodyPhase

    data class Ready(val entries: List<Body.Entry>, val whole: Boolean) : BodyPhase
}

/** Where the person's caret is: out of the page, in its title, or in one block. */
sealed interface Focus {
    data object Away : Focus

    data object Title : Focus

    /** The block keyed `key`, which names it across every id its row moves through. */
    data class InBlock(val key: String) : Focus

    val block: String?
        get() = (this as? InBlock)?.key
}

sealed interface FocusTarget {
    data class TitleAt(val offset: Int) : FocusTarget

    /** The block made under `key`, which names it across every id its row moves through. */
    data class BlockAt(val key: String, val selection: TextRange) : FocusTarget
}

/**
 * A page's body as its rows of blocks, each shown by its own text field and written by the block
 * functions (`demos/notes/convex/blocks.ts`). A private space's block is the same call, its text
 * sealed to the space by the client and its value computed on the device that opens it
 * (`docs/spec/fields/sealed.yaml, Call`).
 */
class Body(
    private val scope: CoroutineScope,
    private val client: ConvexClient,
    private val page: PageId,
    private val space: SpaceId,
    private val onMergeIntoTitle: (String) -> Int,
) {
    data class Entry(val id: BlockId, val key: String, val parent: BlockId?, val depth: Int, val number: Int)

    /** The slash menu open in the block keyed `key`. */
    data class Slash(val key: String, val start: Int, val query: String)

    private enum class Loaded { None, Prefix, Whole }

    private var loadedState = Loaded.None
    /** The entries as last laid, which a walk that resumes grows in place ([Prefix]). */
    private var laid = Prefix.empty<Entry>()
    private val _entries = MutableStateFlow<List<Entry>>(laid)
    val entries: StateFlow<List<Entry>> = _entries.asStateFlow()

    private val _phase = MutableStateFlow<BodyPhase>(BodyPhase.Asked)
    val phase: StateFlow<BodyPhase> = _phase.asStateFlow()

    /** How the last intent ended: answered, or refused with why until the next lands or a retry. */
    private sealed interface Outcome {
        data object Answered : Outcome

        data class Refused(val failure: Failure) : Outcome
    }

    private var outcome: Outcome = Outcome.Answered
    private val _failure = MutableStateFlow<Failure?>(null)
    val failure: StateFlow<Failure?> = _failure.asStateFlow()

    private val _focusTarget = MutableStateFlow<FocusTarget?>(null)
    val focusTarget: StateFlow<FocusTarget?> = _focusTarget.asStateFlow()

    private val _focus = MutableStateFlow<Focus>(Focus.Away)
    val focus: StateFlow<Focus> = _focus.asStateFlow()

    /**
     * The view's per-block state names each block by its key, which stays while its id moves
     * (docs/spec/storage/ids.md, Settled), so a row landing at a new id leaves it where it was.
     */
    private val _heldFocus = MutableStateFlow<String?>(null)
    val heldFocus: StateFlow<String?> = _heldFocus.asStateFlow()

    private val _slash = MutableStateFlow<Slash?>(null)
    val slash: StateFlow<Slash?> = _slash.asStateFlow()

    private val _dragging = MutableStateFlow<String?>(null)
    val dragging: StateFlow<String?> = _dragging.asStateFlow()

    private val _selected = MutableStateFlow<Set<String>>(emptySet())
    val selected: StateFlow<Set<String>> = _selected.asStateFlow()

    private val _collapsed = MutableStateFlow<Set<BlockId>>(emptySet())
    val collapsed: StateFlow<Set<BlockId>> = _collapsed.asStateFlow()

    private val _uploads = MutableStateFlow<List<Upload>>(emptyList())
    val uploads: StateFlow<List<Upload>> = _uploads.asStateFlow()

    private val running = MutableStateFlow(0)

    private val blocks = HashMap<BlockId, Block>()

    /** Every block by the key it was made under, which stays while its id changes. */
    private val keyed = HashMap<String, Block>()
    private var copied: List<BlockRow> = emptyList()

    /**
     * One level of the page, read as `demos/notes/lib/outline.ts` reads it: the blocks beneath one
     * block (the top level's under null), a page at a time in their order, and what the last read
     * met of them. A read looks up only the rows between the first and last that differ, and lays
     * again only when the ids moved other than by a page landing at the end of a level still loading.
     */
    private class Level(val pages: Pages<BlockRow>) {
        var taken: List<BlockRow> = emptyList()
        val ids = ArrayList<BlockId>()
        var done = false
    }

    /**
     * What a read rewrote of one level: its rows from [start] up to the last [end] it left in place,
     * which the level took and its pages now answer in their stead.
     */
    private class Span(val start: Int, val end: Int) {
        fun upTo(count: Int): Int = count - end
    }

    /**
     * The span of `level` that `results` rewrote: only the rows its pages rewrote since the last read
     * are compared, by identity from each end.
     */
    private fun span(level: Level, results: List<BlockRow>): Span {
        val taken = level.taken
        var start = minOf(level.pages.take(), taken.size)
        while (start < results.size && start < taken.size && results[start] === taken[start]) start++
        var end = 0
        while (end < results.size - start && end < taken.size - start && results[results.size - 1 - end] === taken[taken.size - 1 - end]) end++
        return Span(start, end)
    }

    /** How many taken rows, across the levels, have the level beneath the block of each id read. */
    private val wanting = HashMap<BlockId, Int>()

    private fun want(id: BlockId, by: Int) {
        val count = (wanting[id] ?: 0) + by
        if (count == 0) wanting.remove(id) else wanting[id] = count
    }

    /** The levels read, by the block each is beneath, null for the top level. */
    private val levels = LinkedHashMap<BlockId?, Level>().apply { put(null, Level(open(null))) }

    private fun open(parent: BlockId?): Pages<BlockRow> =
        client.pages<BlockRow>(scope, "pages:blocks", mapOf("id" to page.raw, "parent" to parent?.raw), Lists.PAGE)

    /**
     * Each level's answer the rows were last read at. The rows are read again once the transition
     * that moved any has reached every subscription, so every level is read at the same change
     * (docs/spec/runtime/kotlin.yaml, Transitioned); a state flow keeps an equal answer, so a new one
     * is a moved read.
     */
    private var readAt: Map<BlockId?, PagesState<BlockRow>>? = null
    private val transitions = scope.launch {
        client.transitionFlow.collect {
            // Each level's pages read this transition too; reading them first keeps every level at
            // it whichever collector the client resumes first.
            levels.values.forEach { it.pages.transitioned() }
            val last = readAt
            if (last != null && last.size == levels.size && levels.all { (parent, level) -> last[parent] === level.pages.current }) {
                return@collect
            }
            readAt = levels.mapValues { it.value.pages.current }
            read()
        }
    }

    fun block(id: BlockId): Block? = blocks[id]

    fun block(key: String): Block? = keyed[key]

    /**
     * The block the person's keys go to, the body's own, never the focused field's: Enter moves it
     * to the block it made as the body reads that block's laid row ([Laid]), while focus follows a
     * frame later, so a key the field still holding focus takes goes here ([routed]). Its offset is its field's selection. Null while the
     * title holds the caret, or no block does.
     */
    private var caret: Block? = null

    /** The block holding the caret, while it is still in the body. */
    val caretBlock: Block?
        get() = caret?.takeIf { blocks[it.id] === it }

    /** The block a key typed into `block`'s field goes to. */
    fun routed(block: Block): Block = caretBlock ?: block

    fun requestFocus(target: FocusTarget) {
        _focusTarget.value = target
        caret = when (target) {
            is FocusTarget.TitleAt -> null
            is FocusTarget.BlockAt -> keyed[target.key]?.also { it.place(target.selection) }
        }
    }

    fun consumeFocus(target: FocusTarget) {
        if (_focusTarget.value == target) _focusTarget.value = null
    }

    fun consumeHeldFocus(key: String) {
        if (_heldFocus.value == key) _heldFocus.value = null
    }

    /**
     * A field took focus: the caret moves there when the person put it there, never when the view
     * is still following an intent a later one has passed (a focus aimed elsewhere is pending).
     */
    fun onBlockFocus(key: String, focused: Boolean) {
        if (focused) {
            _focus.value = Focus.InBlock(key)
            val aimed = _focusTarget.value
            if (aimed == null || (aimed as? FocusTarget.BlockAt)?.key == key) keyed[key]?.let { caret = it }
        } else if (_focus.value.block == key) {
            _focus.value = Focus.Away
        }
    }

    fun onTitleFocus(focused: Boolean) {
        if (focused) {
            val aimed = _focusTarget.value
            if (aimed == null || aimed is FocusTarget.TitleAt) caret = null
            _focus.value = Focus.Title
            _slash.value = null
        } else if (_focus.value == Focus.Title) {
            _focus.value = Focus.Away
        }
    }

    fun openSlash(slash: Slash) {
        _slash.value = slash
    }

    fun dismissSlash() {
        _slash.value = null
    }

    fun startDrag(key: String) {
        _dragging.value = key
    }

    fun endDrag() {
        _dragging.value = null
    }

    fun toggleSelect(key: String) {
        _selected.update { current -> if (key in current) current - key else current + key }
    }

    fun clearSelection() {
        _selected.value = emptySet()
    }

    fun extendSelection(key: String, down: Boolean) {
        val at = _entries.value.indexOfFirst { it.key == key } + if (down) 1 else -1
        val neighbor = _entries.value.getOrNull(at)?.key
        _selected.update { current ->
            if (neighbor != null) current + key + neighbor else current + key
        }
    }

    fun reopen() {
        if (_phase.value is BodyPhase.Failed) _phase.value = BodyPhase.Asked
        for (level in levels.values) level.pages.reopen()
    }

    fun close() {
        transitions.cancel()
        for (level in levels.values) level.pages.close()
    }

    suspend fun settle() {
        for (block in blocks.values) block.title.settle()
        running.first { it == 0 }
    }

    fun retry() {
        outcome = Outcome.Answered
        refreshFailure()
        for (block in blocks.values) block.title.retry()
    }

    private fun refreshFailure() {
        _failure.value = (outcome as? Outcome.Refused)?.failure
            ?: blocks.values.firstNotNullOfOrNull { it.title.failure.value }
    }

    @Stable
    inner class Block(id: BlockId, val key: String) {
        /**
         * The block's id: its optimistic row's until the write that made it lands its row ([Laid]),
         * then its row's, which moves once more when the deployment settles it.
         */
        var id: BlockId = id
            private set

        fun landed(at: BlockId) {
            id = at
        }

        private val _row = MutableStateFlow<BlockRow?>(null)
        val rowState: StateFlow<BlockRow?> = _row.asStateFlow()
        val row: BlockRow?
            get() = _row.value

        val field = TextFieldState()
        val title = Title(scope) { base, next -> keystroke(this@Block.key, base, next) }
        private var initialized = false

        val type: String
            get() = _row.value?.type ?: "paragraph"

        val isText: Boolean
            get() = _row.value?.line ?: true

        private val failing = scope.launch { title.failure.collect { refreshFailure() } }

        fun close() {
            failing.cancel()
            refreshFailure()
        }

        /**
         * A key typed into this block's field: the block holding the caret takes it ([routed]),
         * this one when the field is the caret's, and another one while focus has not followed it,
         * this field then left as it was.
         */
        val input = InputTransformation {
            val to = routed(this@Block)
            if (to === this@Block) return@InputTransformation accept()
            val change = Change(originalText.toString(), asCharSequence().toString())
            revertAllChanges()
            to.put(change.end - change.prefix, change.inserted)
        }

        /** The caret at `selection`, in the text the field shows. */
        fun place(selection: TextRange) {
            val length = field.text.length
            field.edit { this.selection = TextRange(minOf(selection.start, length), minOf(selection.end, length)) }
        }

        /** A key at the caret: `removed` units before it deleted (or the selection), then `inserted`. */
        fun put(removed: Int, inserted: String) {
            field.edit {
                val from = if (selection.collapsed) maxOf(0, selection.start - removed) else selection.min
                replace(from, selection.max, inserted)
                selection = TextRange(from + inserted.length)
                accept()
            }
        }

        private fun TextFieldBuffer.accept() {
            val typed = asCharSequence()
            val newline = typed.indexOf('\n')
            if (newline >= 0 && type != "codeBlock") {
                replace(newline, newline + 1, "")
                for (at in asCharSequence().indices.reversed()) {
                    if (asCharSequence()[at] == '\n') replace(at, at + 1, " ")
                }
                val next = asCharSequence().toString()
                type(next)
                val current = row
                if (current != null && enter(this@Block, current, newline, next)) {
                    replace(newline, length, "")
                    title.shown(next.substring(0, newline))
                }
                selection = TextRange(newline)
                return
            }
            val next = typed.toString()
            if (next == originalText.toString()) return
            val cursor = selection.end
            val prefix = if (type == "codeBlock") null else next.substring(0, minOf(cursor, next.length)).takeIf { it in SHORTCUTS }
            if (prefix != null) {
                val kind = SHORTCUTS.getValue(prefix)
                _slash.value = null
                replace(0, prefix.length, "")
                selection = TextRange(0)
                type(asCharSequence().toString())
                convert(this@Block.id, kind.first, kind.second, prefix)
                return
            }
            type(next)
            slashed(this@Block.key, next, cursor)
        }

        fun type(next: String) {
            title.type(next)
        }

        @OptIn(ExperimentalFoundationApi::class)
        fun read(next: BlockRow) {
            _row.value = next
            if (field.text.toString() != title.draft) return
            title.read(next.content.text)
            if (title.failure.value != null) return
            val first = !initialized
            initialized = true
            lay(next.content.text)
            if (first) field.undoState.clearHistory()
        }

        private fun lay(nextText: String) {
            val was = field.text.toString()
            if (was == nextText) return
            val change = Change(was, nextText)
            field.edit {
                val kept = selection
                replace(change.prefix, change.end, change.inserted)
                selection = TextRange(change.map(kept.start), change.map(kept.end))
            }
        }
    }

    private suspend fun keystroke(key: String, base: String?, next: String) {
        call<Unit?>(
            "blocks:type",
            mapOf("space" to space.raw, "block" to key, "text" to next) + (base?.let { mapOf("base" to it) } ?: emptyMap()),
        )
    }

    private val rows = HashMap<BlockId, BlockRow>()

    /** A caret waiting for the block a write made under `key` until its row is read. */
    private data class Aim(val key: String, val selection: TextRange)

    private var aim: Aim? = null

    fun children(id: BlockId): List<BlockId> = levels[id]?.ids?.toList().orEmpty()

    /** A level being walked: the blocks beneath `level`, the top level's when null. */
    private class Frame(val level: BlockId?, val depth: Int) {
        var at = 0
        var number = 0
    }

    /** Where the last walk stopped, at the end of the first level still loading; null to start over. */
    private var frames: ArrayList<Frame>? = null
    private val seen = HashSet<BlockId>()

    private fun syncPhase() {
        val failed = levels.values.firstNotNullOfOrNull { level -> level.pages.current.takeIf { it.broken } }
        when {
            failed != null ->
                _phase.value = BodyPhase.Failed(failed.failureOrNull ?: return, failed.codeOrNull)
            loadedState != Loaded.None ->
                _phase.value = BodyPhase.Ready(_entries.value, loadedState == Loaded.Whole)
            else ->
                _phase.value = BodyPhase.Asked
        }
    }

    /**
     * Opens the level beneath each block a read brought whose row is `nested`, and closes each level
     * whose block no longer is, the levels beneath it with it: a block still under its optimistic id
     * has no level to read yet. Only the spans the read rewrote are counted, so a page landing costs
     * its own rows. Returns the rows the closed levels held, which leave with them unless another
     * level holds them.
     */
    private fun follow(spans: Map<BlockId?, Span>, answered: Map<BlockId?, List<BlockRow>>): ArrayList<BlockRow> {
        val touched = HashSet<BlockId>()
        for ((parent, span) in spans) {
            val level = levels[parent] ?: continue
            val results = answered[parent] ?: continue
            for (at in span.start until span.upTo(level.taken.size)) {
                val row = level.taken[at]
                if (nests(row)) {
                    want(row.id, -1)
                    touched.add(row.id)
                }
            }
            for (at in span.start until span.upTo(results.size)) {
                val row = results[at]
                if (nests(row)) {
                    want(row.id, 1)
                    touched.add(row.id)
                }
            }
        }
        val left = ArrayList<BlockRow>()
        val closing = ArrayDeque(touched.filter { it !in wanting })
        while (closing.isNotEmpty()) {
            val id = closing.removeFirst()
            val level = levels.remove(id) ?: continue
            level.pages.close()
            left.addAll(level.taken)
            for (row in answered[id] ?: level.taken) {
                if (!nests(row)) continue
                want(row.id, -1)
                if (row.id !in wanting) closing.add(row.id)
            }
        }
        for (id in touched) if (id in wanting && id !in levels) levels[id] = Level(open(id))
        return left
    }

    /** Whether a level is read beneath `row`: a block still under its optimistic id has none yet. */
    private fun nests(row: BlockRow): Boolean = row.nested && !row.id.raw.startsWith("optimistic:")

    private fun read() {
        val top = levels[null]?.pages?.current
        if (top == null || top is PagesState.LoadingFirst || levels.values.any { it.pages.current.broken }) {
            syncPhase()
            return
        }
        for (level in levels.values) {
            val state = level.pages.current
            if (state is PagesState.Loaded && state.tail == PagesState.Tail.CanLoadMore) level.pages.loadMore()
        }
        val answered = levels.mapValues { it.value.pages.current.items }
        val spans = levels.mapValues { (parent, level) -> span(level, answered.getValue(parent)) }
        val departed = follow(spans, answered)
        var reshaped = false
        var grown = false
        var resumed = false
        var aimed: FocusTarget? = null
        val arrived = HashSet<BlockId>()
        for (parent in levels.keys.toList()) {
            val level = levels[parent] ?: continue
            val results = answered[parent] ?: level.pages.current.items
            val taken = level.taken
            val span = spans[parent] ?: span(level, results)
            val start = span.start
            val end = span.end
            for (at in start until results.size - end) {
                val row = results[at]
                arrived.add(row.id)
                val was = rows.put(row.id, row)
                val waiting = aim
                if (waiting != null && waiting.key == row.key) {
                    aimed = FocusTarget.BlockAt(row.key, waiting.selection)
                    aim = null
                }
                if (row.id in seen && was != null &&
                    (was.type != row.type || was.props["start"] != row.props["start"] || was.nested != row.nested)
                ) {
                    reshaped = true
                }
                if (was == null) grown = true
                val block = blocks[row.id] ?: keyed[row.key]?.let { landed(it, row.id) } ?: Block(row.id, row.key).also {
                    blocks[row.id] = it
                    keyed[row.key] = it
                }
                block.read(row)
            }
            for (at in start until taken.size - end) departed.add(taken[at])
            level.taken = results
            val fresh = ArrayList<BlockId>(results.size - end - start)
            for (at in start until results.size - end) fresh.add(results[at].id)
            val old = level.ids.subList(start, level.ids.size - end)
            val shifted = old != fresh
            val done = level.pages.current.isExhausted
            if (shifted || done != level.done) {
                // Grown only at its end: the rows after the span stay, and the span's old ids begin its new ones.
                val grew = !shifted || (end == 0 && fresh.size >= old.size && fresh.subList(0, old.size) == old)
                if (!level.done && grew) {
                    resumed = true
                } else if (parent == null || parent in seen) {
                    reshaped = true
                }
            }
            old.clear()
            level.ids.addAll(start, fresh)
            level.done = done
        }
        // A row a level left stays while another level holds it: a move lands in one level's answer
        // and leaves the other's in its own.
        val gone = departed.filter { it.id !in arrived }
        val kept = if (gone.isEmpty()) emptySet() else levels.values.flatMapTo(HashSet()) { level -> level.taken.map { it.id } }
        for (row in gone) {
            val id = row.id
            if (id in kept) continue
            rows.remove(id)
            blocks[id]?.takeIf { it.id == id }?.let {
                blocks.remove(id)
                keyed.remove(it.key)
                if (it.key in _selected.value) _selected.update { selected -> selected - it.key }
                it.close()
            }
            reshaped = true
        }
        val first = loadedState == Loaded.None
        if (loadedState != Loaded.Whole && levels.values.all { it.done }) {
            loadedState = Loaded.Whole
            grown = true
        }
        if (reshaped || first) frames = null
        if (frames == null || grown || resumed) lay()
        if (loadedState == Loaded.None) loadedState = Loaded.Prefix
        syncPhase()
        if (aimed != null) requestFocus(aimed)
    }

    /**
     * The entries the levels spell: each block once, in its level's order, beneath a block only when
     * it is not collapsed; until every page answered, the prefix up to the end of the first level
     * still loading (`docs/spec/principles.yaml, Deterministic`). A level that grows only at its end
     * resumes the walk where it stopped.
     */
    private fun lay() {
        val resumed = frames
        val walk = resumed ?: arrayListOf(Frame(null, 0))
        val next = ArrayList<Entry>()
        if (resumed == null) seen.clear()
        while (walk.isNotEmpty()) {
            val frame = walk.last()
            val level = levels[frame.level]
            val ids = level?.ids.orEmpty()
            if (frame.at >= ids.size) {
                if (level?.done != true) break
                walk.removeAt(walk.size - 1)
                continue
            }
            val id = ids[frame.at]
            frame.at++
            val row = rows[id] ?: continue
            if (!seen.add(id)) continue
            frame.number = if (row.type == "numberedListItem") {
                val customStart = (row.props["start"] as? JsonPrimitive)?.doubleOrNull?.toInt()
                if (frame.number == 0) customStart ?: 1 else frame.number + 1
            } else {
                0
            }
            next.add(Entry(id, row.key, frame.level, frame.depth, frame.number))
            if (row.nested && !id.raw.startsWith("optimistic:") && id !in _collapsed.value) {
                walk.add(Frame(id, frame.depth + 1))
            }
        }
        frames = walk
        if (resumed != null) {
            if (next.isEmpty()) return
            laid = laid.cut(laid.size, next)
            _entries.value = laid
            return
        }
        if (next == laid) return
        laid = Prefix.of(next)
        _entries.value = laid
    }

    /**
     * The block keyed as `block` is read at `id`: a block once its optimistic row's write lands its
     * row, or any row whose id the deployment's copy settled (docs/spec/storage/ids.md, Settled). It
     * keeps its field, its caret and its focus, which name it by its key.
     */
    private fun landed(block: Block, id: BlockId): Block {
        blocks.remove(block.id)
        blocks[id] = block
        block.landed(id)
        return block
    }

    fun toggleCollapse(id: BlockId) {
        _collapsed.update { current -> if (id in current) current - id else current + id }
        frames = null
        lay()
        syncPhase()
    }

    private fun index(id: BlockId): Int = _entries.value.indexOfFirst { it.id == id }

    fun previous(id: BlockId): Block? =
        _entries.value.subList(0, maxOf(0, index(id))).asReversed().firstNotNullOfOrNull {
            blocks[it.id]?.takeIf { block -> block.isText }
        }

    fun following(id: BlockId): Block? =
        _entries.value.drop(index(id) + 1).firstNotNullOfOrNull {
            blocks[it.id]?.takeIf { block -> block.isText }
        }

    fun entry(id: BlockId): Entry? = _entries.value.getOrNull(index(id))

    /**
     * Return in the title opened a line holding `tail`. An empty head, the page's first top-level
     * block when a paragraph, takes it as a keystroke; any other head stays under a new paragraph.
     */
    fun splitFromTitle(tail: String) {
        val head = _entries.value.firstOrNull { it.depth == 0 }?.let { blocks[it.id] }
        if (head != null && head.type == "paragraph" && head.field.text.isEmpty()) {
            requestFocus(FocusTarget.BlockAt(head.key, TextRange(0)))
            if (tail.isNotEmpty()) {
                head.put(0, tail)
                head.place(TextRange(0))
            }
            return
        }
        val key = minted()
        aim = Aim(key, TextRange(0))
        insert(null, null, key, "paragraph", PARAGRAPH, tail)
    }

    /**
     * Enter at `at` of `text`, what `block` shows: an empty list item leaves its list, and anything
     * else splits there, the new block laid by the write's optimistic update ([Laid]) and the caret
     * moving to its start once the body reads it. Whether it split.
     */
    private fun enter(block: Block, row: BlockRow, at: Int, text: String): Boolean {
        if (text.isEmpty() && row.type in LISTS) {
            if ((entry(block.id)?.depth ?: 0) > 0) outdent(block.id) else set(block.id, "paragraph", emptyMap())
            return false
        }
        val (type, props) = nextKind(row)
        val cut = text.codePointCount(0, minOf(at, text.length))
        val rest = marks(row.content).filter { it.to > cut }.map { it.copy(from = maxOf(it.from, cut) - cut, to = it.to - cut) }
        val key = minted()
        val tail = text.substring(minOf(at, text.length))
        val plain = props.mapValues { it.value.plain() }
        aim = Aim(key, TextRange(0))
        send(
            "blocks:split",
            mapOf(
                "space" to space.raw,
                "block" to block.key,
                "at" to at.toDouble(),
                "key" to key,
                "type" to type,
                "props" to plain,
                "base" to text,
            ),
            Laid.parted(page, block.key, at, key, type, plain, text),
        )
        if (rest.isNotEmpty()) edit(key, tail, rest)
        return true
    }

    private fun edit(key: String, text: String, marks: List<Mark>) {
        send("blocks:edit", mapOf("space" to space.raw, "block" to key, "content" to Content(text, marks).wire()))
    }

    private fun nextKind(row: BlockRow): Pair<String, Map<String, JsonElement>> =
        if (row.type in LISTS) {
            row.type to (row.props + if (row.type == "checkListItem") mapOf("checked" to JsonPrimitive(false)) else emptyMap())
        } else {
            "paragraph" to PARAGRAPH.mapValues { JsonPrimitive(it.value.toString()) }
        }

    fun backspace(block: Block) {
        val row = block.row ?: return
        if (row.type != "paragraph") return set(block.id, "paragraph", emptyMap())
        val into = previous(block.id)
        if (into == null) {
            val tail = block.field.text.toString()
            val titleOffset = onMergeIntoTitle(tail)
            for (child in children(block.id).asReversed()) outdent(child)
            send("blocks:remove", mapOf("blocks" to listOf(block.key)))
            requestFocus(FocusTarget.TitleAt(titleOffset))
            return
        }
        val at = into.field.text.length
        send("blocks:merge", mapOf("block" to block.key, "into" to into.key), Laid.merged(page, block.key, into.key))
        requestFocus(FocusTarget.BlockAt(into.key, TextRange(at)))
    }

    fun indent(id: BlockId) {
        val key = named(id) ?: return
        send("blocks:indent", mapOf("block" to key))
    }

    fun outdent(id: BlockId) {
        val key = named(id) ?: return
        send("blocks:outdent", mapOf("block" to key))
    }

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
        val args = mapOf(
            "space" to space.raw,
            "block" to block.key,
            "base" to base,
            "from" to selection.min.toDouble(),
            "to" to selection.max.toDouble(),
            "key" to key,
            "value" to set?.plain(),
        )
        send("blocks:mark", args)
    }

    fun marked(block: Block, key: String, selection: TextRange): Boolean {
        val row = block.row ?: return false
        val text = row.content.text
        if (selection.collapsed) return false
        val covered = BooleanArray(selection.length)
        for (mark in marks(row.content)) {
            if (mark.key != key) continue
            val from = utf16(text, mark.from)
            val to = utf16(text, mark.to)
            for (at in maxOf(from, selection.min) until minOf(to, selection.max)) {
                covered[at - selection.min] = true
            }
        }
        return covered.isNotEmpty() && covered.all { it }
    }

    fun set(id: BlockId, type: String, props: Map<String, Any?>) {
        val row = blocks[id]?.row ?: return
        val kept = row.props.mapValues { it.value.plain() }.filterKeys { it in SHARED }
        if (_focus.value.block == row.key) _heldFocus.value = row.key
        val next = defaults(type) + kept + props
        send("blocks:set", mapOf("block" to row.key, "type" to type, "props" to next))
    }

    fun check(id: BlockId) {
        val row = blocks[id]?.row ?: return
        val checked = (row.props["checked"] as? JsonPrimitive)?.booleanOrNull ?: false
        set(id, row.type, mapOf("checked" to !checked))
    }

    /** The cell at [column] of the table row keyed [line] set to [text], unless it already holds it. */
    fun cell(id: BlockId, line: String, column: Int, text: String) {
        val row = blocks[id]?.row ?: return
        val held = (row.table as? JsonArray).orEmpty()
            .mapNotNull { it as? JsonObject }
            .firstOrNull { (it["_id"] as? JsonPrimitive)?.content == line }
            ?.let { (it["cells"] as? JsonArray)?.getOrNull(column) as? JsonPrimitive }
            ?.content ?: return
        if (held == text) return
        send("blocks:cell", mapOf("space" to space.raw, "block" to row.key, "row" to line, "column" to column, "text" to text))
    }

    private fun slashed(key: String, text: String, cursor: Int) {
        val before = text.substring(0, minOf(cursor, text.length))
        val start = before.lastIndexOf('/')
        val query = if (start >= 0) before.substring(start + 1) else null
        _slash.value = if (query != null && (start == 0 || before[start - 1].isWhitespace()) && query.none { it.isWhitespace() }) {
            Slash(key, start, query)
        } else {
            null
        }
    }

    private fun convert(id: BlockId, type: String, props: Map<String, Any?>, strip: String) {
        val row = blocks[id]?.row ?: return
        val kept = row.props.mapValues { it.value.plain() }.filterKeys { it in SHARED }
        if (_focus.value.block == row.key) _heldFocus.value = row.key
        val next = defaults(type) + kept + props
        send(
            "blocks:convert",
            mapOf("space" to space.raw, "block" to row.key, "type" to type, "props" to next, "strip" to strip),
            Laid.converted(page, row.key, type, next, strip),
        )
    }

    fun choose(type: String, props: Map<String, Any?>) {
        val open = _slash.value ?: return
        _slash.value = null
        val block = keyed[open.key] ?: return
        val typed = block.field.text.toString()
        val end = minOf(block.field.selection.end, typed.length)
        val strip = if (open.start < end) typed.substring(open.start, end) else ""
        val from = if (open.start > 0 && typed[open.start - 1] == ' ') open.start - 1 else open.start
        if (type == "divider" || type == "image") {
            if (strip.isNotEmpty()) {
                block.field.edit { replace(from, end, "") }
                block.type(block.field.text.toString())
            }
            if (type == "image") return
            insert(named(entry(block.id)?.parent), block.key, minted(), "divider", emptyMap(), "")
            requestFocus(FocusTarget.BlockAt(block.key, TextRange(from)))
            return
        }
        if (open.start == 0) return convert(block.id, type, props, strip)
        if (strip.isNotEmpty()) {
            block.field.edit { replace(from, end, "") }
            block.type(block.field.text.toString())
        }
        set(block.id, type, props)
    }

    /** The key of block `id`, or null for no block: the top of the page, or the start of a parent. */
    private fun named(id: BlockId?): String? = id?.let { blocks[it]?.key }

    /** `blocks:insert`: a block of `text` made under `key`, under `parent` after `after` (keys). */
    private fun insert(parent: String?, after: String?, key: String, type: String, props: Map<String, Any?>, text: String) {
        send(
            "blocks:insert",
            mapOf(
                "space" to space.raw,
                "page" to page.raw,
                "parent" to parent,
                "after" to after,
                "key" to key,
                "type" to type,
                "props" to props,
                "text" to text,
            ),
            Laid.inserted(space, page, parent, after, key, type, props, text),
        )
    }

    fun append(type: String = "paragraph") {
        val currentEntries = _entries.value
        val last = currentEntries.lastOrNull { it.parent == null }
        val lastBlock = last?.let { blocks[it.id] }
        if (type == "paragraph" && lastBlock != null && lastBlock.type == "paragraph" && lastBlock.field.text.isEmpty()) {
            requestFocus(FocusTarget.BlockAt(lastBlock.key, TextRange(0)))
            return
        }
        val key = minted()
        aim = Aim(key, TextRange(0))
        insert(null, lastBlock?.key, key, type, defaults(type), "")
    }

    fun move(id: BlockId, above: Entry?, below: Entry?) {
        val (parent, after) = if (above != null && below?.parent == above.id) above.id to null else above?.parent to above?.id
        if (after == id) return
        var up = parent
        while (up != null) {
            if (up == id) return
            up = entry(up)?.parent
        }
        val key = named(id) ?: return
        send("blocks:move", mapOf("block" to key, "parent" to named(parent), "after" to named(after)))
    }

    private val chosen: List<BlockId>
        get() {
            val picked = _selected.value
            return _entries.value
                .filter { entry ->
                    entry.key in picked &&
                        generateSequence(entry.parent) { parent -> entry(parent)?.parent }.none { blocks[it]?.key in picked }
                }
                .map { it.id }
        }

    fun copy(): String {
        copied = chosen.mapNotNull { blocks[it]?.row }
        return copied.joinToString("\n") { it.content.text }
    }

    fun removeSelected() {
        val keys = chosen.mapNotNull { named(it) }
        _selected.value = emptySet()
        if (keys.isNotEmpty()) send("blocks:remove", mapOf("blocks" to keys))
    }

    fun turnSelected(type: String, props: Map<String, Any?>) {
        for (id in chosen) set(id, type, props)
    }

    fun paste(after: BlockId?, plain: String?) {
        // Each pasted row is a new block, made under the fresh key its insert sends: a copied row's
        // own key names the block it was copied from.
        val rows = copied.takeIf { it.isNotEmpty() && it.joinToString("\n") { row -> row.content.text } == plain }
            ?.map { it.copy(key = minted()) }
            ?: plain?.split("\n")?.map { line -> BlockRow(
                    BlockId(""),
                    key = minted(),
                    type = "paragraph",
                    sealedProps = Sealed.Open(emptyMap()),
                    sealedContent = Sealed.Open(BlockRow.Rich(line, emptyList())),
                ) }
            ?: return
        val start = after ?: _entries.value.lastOrNull { it.parent == null }?.id
        val parent = named(start?.let { entry(it)?.parent })
        var previous = named(start)
        for (row in rows) {
            val marked = marks(row.content)
            insert(parent, previous, row.key, row.type, row.props.mapValues { it.value.plain() }, row.content.text)
            if (marked.isNotEmpty()) edit(row.key, row.content.text, marked)
            previous = row.key
        }
    }

    private fun token(url: String): String? =
        url.substringAfter(FILES, missingDelimiterValue = "").takeIf { url.contains(FILES) }

    /**
     * Where an attachment's file is read from: `files:resolve` of the token its address names, asked
     * while it answers none (its bytes not on this device yet), or the read's refusal.
     */
    fun resolve(url: String): Flow<Address> {
        val token = token(url) ?: return flowOf(if (url.isEmpty()) Address.Asked else Address.At(url))
        return flow {
            client.subscribe<String?>("files:resolve", mapOf("token" to Uri.decode(token)))
                .collect { result ->
                    result.fold(
                        { emit(it?.takeIf { address -> address.isNotEmpty() }?.let(Address::At) ?: Address.Asked) },
                        { emit(Address.Failed(explain(it))) },
                    )
                }
        }
    }

    sealed interface Address {
        data object Asked : Address

        data class At(val url: String) : Address

        data class Failed(val failure: Failure) : Address
    }

    sealed interface UploadState {
        data object Underway : UploadState

        data class Failed(val failure: Failure) : UploadState
    }

    /**
     * An image being stored through Convex's upload flow (`files:generateUploadUrl`, then a POST of
     * its bytes) and placed after block `after` (the top of the body when null), online or offline;
     * the block it makes is keyed by its file's token, and `blocks:image` seals a private space's
     * file (docs/spec/fields/sealed.yaml, File).
     */
    @Stable
    inner class Upload(
        val after: BlockId?,
        private val parentKey: String?,
        private val afterKey: String?,
        val preview: ImageBitmap,
        val name: String,
        val contentType: String,
        private val bytes: ByteArray,
    ) {
        val token: String = minted()
        private val _state = MutableStateFlow<UploadState>(UploadState.Underway)
        val state: StateFlow<UploadState> = _state.asStateFlow()

        fun store() {
            _state.value = UploadState.Underway
            previews[FILES + Uri.encode(token)] = preview
            scope.launch {
                try {
                    val url = call<String>("files:generateUploadUrl", emptyMap())
                    val file = client.upload(url, bytes, contentType)
                    call<String>(
                        "blocks:image",
                        mapOf(
                            "space" to space.raw,
                            "page" to page.raw,
                            "token" to token,
                            "parent" to parentKey,
                            "after" to afterKey,
                            "key" to token,
                            "file" to file,
                            "type" to "image",
                            "props" to mapOf(
                                "backgroundColor" to "default",
                                "caption" to "",
                                "height" to preview.height.toDouble(),
                                "name" to name,
                                "previewWidth" to preview.width.toDouble(),
                                "showPreview" to true,
                                "textAlignment" to "left",
                                "url" to FILES + Uri.encode(token),
                                "width" to preview.width.toDouble(),
                            ),
                        ),
                    )
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    _state.value = UploadState.Failed(explain(error))
                    return@launch
                }
                _uploads.update { it - this@Upload }
            }
        }
    }

    val previews = HashMap<String, ImageBitmap>()

    fun image(bytes: ByteArray, preview: ImageBitmap, name: String, contentType: String) {
        val at = _focus.value.block?.let { key -> _entries.value.firstOrNull { it.key == key } }
            ?: _entries.value.lastOrNull { it.parent == null }
        val upload = Upload(at?.id, named(at?.parent), named(at?.id), preview, name, contentType, bytes)
        _uploads.update { it + upload }
        upload.store()
    }

    /**
     * Calls `name` now, its optimistic update `laid` laid before the call first waits, and its
     * failure shown until the next intent answers. A device runs its writes in the order they are
     * called, and each new block is named by the key its write sends, so the next keystroke's write
     * lands in the rows this one leaves without waiting for it to answer.
     */
    private fun send(name: String, args: Map<String, Any?>, laid: (OptimisticLocalStore.() -> Unit)? = null) {
        running.update { it + 1 }
        scope.launch(start = CoroutineStart.UNDISPATCHED) {
            outcome = try {
                call<JsonElement>(name, args, laid)
                Outcome.Answered
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Outcome.Refused(explain(error))
            } finally {
                running.update { it - 1 }
            }
            refreshFailure()
        }
    }

    private suspend inline fun <reified T> call(
        name: String,
        args: Map<String, Any?>,
        noinline laid: (OptimisticLocalStore.() -> Unit)? = null,
    ): T {
        scope.launch(Dispatchers.Default) { Perf.bytes(name, args) }
        return when {
            name.startsWith("local/") -> client.action<T>(name, args)
            laid != null -> client.mutation<T>(name, args, laid)
            else -> client.mutation<T>(name, args)
        }
    }

    companion object {
        val PARAGRAPH: Map<String, Any?> = mapOf(
            "backgroundColor" to "default",
            "textColor" to "default",
            "textAlignment" to "left",
        )

        private const val FILES = "/__convex_embedded/file/"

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

        fun minted(): String = UUID.randomUUID().toString()

        val LISTS = setOf("bulletListItem", "numberedListItem", "checkListItem", "toggleListItem")
        private val SHARED = setOf("backgroundColor", "textColor")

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
