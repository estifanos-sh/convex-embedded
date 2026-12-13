package dev.convex.embedded.notes

import android.net.Uri
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.runtime.Stable
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.text.TextRange
import dev.convex.android.ConvexClient
import dev.convex.android.EmbeddedErrorCode
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

sealed interface BodyPhase {
    data object Asked : BodyPhase

    data class Failed(val failure: Failure, val code: EmbeddedErrorCode?) : BodyPhase

    data class Ready(val entries: List<Body.Entry>, val whole: Boolean) : BodyPhase
}

sealed interface FocusTarget {
    data class TitleAt(val offset: Int) : FocusTarget

    data class BlockAt(val id: BlockId, val selection: TextRange) : FocusTarget
}

/**
 * A page's body as its rows of blocks, each shown by its own text field and written by the block
 * functions (`demos/notes/convex/blocks.ts`). A private space's block is sealed, and a handler
 * sees only its envelope (`docs/spec/fields/sealed.yaml, Blind`), so this device computes each of
 * its intents' values over the plaintext ([Content]) and writes them whole through `blocks:sealed*`.
 */
class Body(
    private val scope: CoroutineScope,
    private val client: ConvexClient,
    private val page: PageId,
    private val space: SpaceId,
    val isPrivate: Boolean,
    private val onMergeIntoTitle: (String) -> Int,
) {
    data class Entry(val id: BlockId, val parent: BlockId?, val depth: Int, val number: Int)

    data class Slash(val id: BlockId, val start: Int, val query: String)

    private enum class Loaded { None, Prefix, Whole }

    private var loadedState = Loaded.None
    private val _entries = MutableStateFlow<List<Entry>>(emptyList())
    val entries: StateFlow<List<Entry>> = _entries.asStateFlow()

    private val _phase = MutableStateFlow<BodyPhase>(BodyPhase.Asked)
    val phase: StateFlow<BodyPhase> = _phase.asStateFlow()

    private val _refused = MutableStateFlow<Failure?>(null)
    private val _blockFailure = MutableStateFlow<Failure?>(null)
    private val _failure = MutableStateFlow<Failure?>(null)
    val failure: StateFlow<Failure?> = _failure.asStateFlow()

    private val _focusTarget = MutableStateFlow<FocusTarget?>(null)
    val focusTarget: StateFlow<FocusTarget?> = _focusTarget.asStateFlow()

    private val _focusedBlock = MutableStateFlow<BlockId?>(null)
    val focusedBlock: StateFlow<BlockId?> = _focusedBlock.asStateFlow()

    private val _titleFocused = MutableStateFlow(false)
    val titleFocused: StateFlow<Boolean> = _titleFocused.asStateFlow()

    private val _heldFocus = MutableStateFlow<BlockId?>(null)
    val heldFocus: StateFlow<BlockId?> = _heldFocus.asStateFlow()

    private val _slash = MutableStateFlow<Slash?>(null)
    val slash: StateFlow<Slash?> = _slash.asStateFlow()

    private val _dragging = MutableStateFlow<BlockId?>(null)
    val dragging: StateFlow<BlockId?> = _dragging.asStateFlow()

    private val _selected = MutableStateFlow<Set<BlockId>>(emptySet())
    val selected: StateFlow<Set<BlockId>> = _selected.asStateFlow()

    private val _collapsed = MutableStateFlow<Set<BlockId>>(emptySet())
    val collapsed: StateFlow<Set<BlockId>> = _collapsed.asStateFlow()

    private val _uploads = MutableStateFlow<List<Upload>>(emptyList())
    val uploads: StateFlow<List<Upload>> = _uploads.asStateFlow()

    private val _kids = MutableStateFlow<Map<BlockId, List<BlockId>>>(emptyMap())

    private var running = 0
    val saving: Boolean
        get() = running > 0 || blocks.values.any { it.title.saving }

    internal var changed: (() -> Unit)? = null

    private val blocks = HashMap<BlockId, Block>()
    private var copied: List<BlockRow> = emptyList()

    private val serial = Mutex()
    private val outline = client.live<List<OrderRow>>(scope, "pages:outline", mapOf("id" to page.raw))
    private val pages = client.pages<BlockRow>(scope, "pages:blocks", mapOf("id" to page.raw), 64.0) { it.id.raw }

    init {
        outline.changed = { read() }
        pages.changed = { read() }
    }

    fun block(id: BlockId): Block? = blocks[id]

    fun requestFocus(target: FocusTarget) {
        _focusTarget.value = target
    }

    fun consumeFocus(target: FocusTarget) {
        if (_focusTarget.value == target) _focusTarget.value = null
    }

    fun consumeHeldFocus(id: BlockId) {
        if (_heldFocus.value == id) _heldFocus.value = null
    }

    fun onBlockFocus(id: BlockId, focused: Boolean) {
        if (focused) {
            _focusedBlock.value = id
            _titleFocused.value = false
        } else if (_focusedBlock.value == id) {
            _focusedBlock.value = null
        }
    }

    fun onTitleFocus(focused: Boolean) {
        _titleFocused.value = focused
        if (focused) {
            _focusedBlock.value = null
            _slash.value = null
        }
    }

    fun openSlash(slash: Slash) {
        _slash.value = slash
    }

    fun dismissSlash() {
        _slash.value = null
    }

    fun startDrag(id: BlockId) {
        _dragging.value = id
    }

    fun endDrag() {
        _dragging.value = null
    }

    fun toggleSelect(id: BlockId) {
        _selected.update { current -> if (id in current) current - id else current + id }
    }

    fun clearSelection() {
        _selected.value = emptySet()
    }

    fun extendSelection(id: BlockId, down: Boolean) {
        val at = index(id) + if (down) 1 else -1
        val neighbor = _entries.value.getOrNull(at)?.id
        _selected.update { current ->
            if (neighbor != null) current + id + neighbor else current + id
        }
    }

    fun reopen() {
        outline.reopen()
        pages.reopen()
    }

    fun close() {
        outline.close()
        pages.close()
    }

    suspend fun settle() {
        for (block in blocks.values) block.title.settle()
        serial.withLock {}
    }

    fun retry() {
        _refused.value = null
        refreshFailure()
        for (block in blocks.values) block.title.retry()
    }

    private fun refreshFailure() {
        _blockFailure.value = blocks.values.firstNotNullOfOrNull { it.title.failure.value }
        _failure.value = _refused.value ?: _blockFailure.value
    }

    @Stable
    inner class Block(val id: BlockId) {
        private val _row = MutableStateFlow<BlockRow?>(null)
        val rowState: StateFlow<BlockRow?> = _row.asStateFlow()
        val row: BlockRow?
            get() = _row.value

        val field = TextFieldState()
        val title = Title(scope) { base, next -> keystroke(this@Block.id, base, next) }
        val written = ArrayList<Held>()
        private var initialized = false

        val type: String
            get() = _row.value?.type ?: "paragraph"

        val isText: Boolean
            get() = _row.value?.line ?: true

        init {
            scope.launch {
                title.failure.collect { refreshFailure() }
            }
        }

        val input = InputTransformation {
            val typed = asCharSequence()
            val newline = typed.indexOf('\n')
            if (newline >= 0 && type != "codeBlock") {
                replace(newline, newline + 1, "")
                for (at in asCharSequence().indices.reversed()) {
                    if (asCharSequence()[at] == '\n') replace(at, at + 1, " ")
                }
                selection = TextRange(newline)
                val next = asCharSequence().toString()
                type(next)
                val current = row
                if (current != null) {
                    scope.launch { enter(this@Block.id, current, newline, next) }
                }
                return@InputTransformation
            }
            val next = typed.toString()
            if (next == originalText.toString()) return@InputTransformation
            val cursor = selection.end
            val prefix = if (type == "codeBlock") null else next.substring(0, minOf(cursor, next.length)).takeIf { it in SHORTCUTS }
            if (prefix != null) {
                val kind = SHORTCUTS.getValue(prefix)
                _slash.value = null
                replace(0, prefix.length, "")
                selection = TextRange(0)
                type(asCharSequence().toString())
                scope.launch { convert(this@Block.id, kind.first, kind.second, prefix) }
                return@InputTransformation
            }
            type(next)
            slashed(this@Block.id, next, cursor)
        }

        fun type(next: String) {
            title.type(next)
        }

        @OptIn(ExperimentalFoundationApi::class)
        fun read(next: BlockRow) {
            _row.value = next
            if (field.text.toString() != title.draft) return
            title.read(next.content.text)
            if (title.saving) return
            val first = !initialized
            initialized = true
            lay(next.content.text)
            if (first) field.undoState.clearHistory()
        }

        private fun lay(nextText: String) {
            val was = field.text.toString()
            if (was == nextText) return
            field.edit {
                var prefix = 0
                while (prefix < was.length && prefix < nextText.length && was[prefix] == nextText[prefix]) prefix++
                var suffix = 0
                while (
                    suffix + prefix < was.length &&
                    suffix + prefix < nextText.length &&
                    was[was.length - 1 - suffix] == nextText[nextText.length - 1 - suffix]
                ) {
                    suffix++
                }
                val map = { at: Int ->
                    when {
                        at <= prefix -> at
                        at >= was.length - suffix -> at + nextText.length - was.length
                        else -> nextText.length - suffix
                    }
                }
                val kept = selection
                replace(prefix, was.length - suffix, nextText.substring(prefix, nextText.length - suffix))
                selection = TextRange(map(kept.start), map(kept.end))
            }
        }
    }

    private suspend fun keystroke(id: BlockId, base: String?, next: String) {
        if (isPrivate) {
            val (args, release) = change(id) { it.copy(content = it.content.typed(base, next)) } ?: return
            var applied = false
            try {
                call<Unit?>("blocks:sealedWrite", args)
                applied = true
            } finally {
                release(applied)
            }
        } else {
            call<Unit?>("blocks:type", mapOf("id" to id.raw, "text" to next) + (base?.let { mapOf("base" to it) } ?: emptyMap()))
        }
    }

    class Held(val value: Plain, var running: Boolean)

    private fun value(id: BlockId): Plain? {
        val block = blocks[id] ?: return null
        return block.written.lastOrNull()?.value ?: block.row?.let { row ->
            Plain(row.type, Content(row.content.text, marks(row.content)), row.props.mapValues { it.value.plain() })
        }
    }

    private fun hold(id: BlockId, value: Plain): (Boolean) -> Unit {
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

    private fun seed(created: BlockId, value: Plain) {
        if (isPrivate) blocks.getOrPut(created) { Block(created) }.written.add(Held(value, false))
    }

    private fun change(id: BlockId, edit: (Plain) -> Plain): Pair<Map<String, Any?>, (Boolean) -> Unit>? {
        val value = edit(value(id) ?: return null)
        return mapOf("space" to space.raw, "id" to id.raw, "type" to value.type, "sealed" to value.sealed()) to hold(id, value)
    }

    private suspend fun seal(id: BlockId, edit: (Plain) -> Plain) {
        val (args, release) = change(id, edit) ?: return
        intent<Unit?>("blocks:sealedWrite", args, release)
    }

    private var taken: List<BlockRow> = emptyList()
    private val rows = HashMap<BlockId, BlockRow>()
    private var top: List<OrderRow>? = null
    private var order: List<BlockId> = emptyList()

    fun children(id: BlockId): List<BlockId> = _kids.value[id].orEmpty()

    private class Frame(val ids: List<BlockId>, val parent: BlockId?, val depth: Int) {
        var at = 0
        var number = 0
    }

    private var frames: ArrayList<Frame>? = null
    private val seen = HashSet<BlockId>()
    private val holes = HashSet<BlockId>()

    private fun syncPhase() {
        val outlineState = outline.current
        val pagesState = pages.current
        when {
            outlineState is QueryState.Failed ->
                _phase.value = BodyPhase.Failed(outlineState.failure, outlineState.code)
            pagesState is PagesState.FailedFirst ->
                _phase.value = BodyPhase.Failed(pagesState.failure, pagesState.code)
            pagesState is PagesState.Loaded && pagesState.tail is PagesState.Tail.FailedMore -> {
                val fail = pagesState.tail
                _phase.value = BodyPhase.Failed(fail.failure, fail.code)
            }
            loadedState != Loaded.None ->
                _phase.value = BodyPhase.Ready(_entries.value, loadedState == Loaded.Whole)
            else ->
                _phase.value = BodyPhase.Asked
        }
    }

    private fun read() {
        val outlineState = outline.current
        val pagesState = pages.current
        if (outlineState is QueryState.Failed || pagesState.broken) {
            syncPhase()
            changed?.invoke()
            return
        }
        val orders = outlineState.valueOrNull ?: run {
            syncPhase()
            return
        }
        if (pagesState is PagesState.LoadingFirst) {
            syncPhase()
            return
        }
        if (pagesState is PagesState.Loaded && pagesState.tail == PagesState.Tail.CanLoadMore) {
            pages.loadMore()
        }
        val results = pagesState.items
        var start = 0
        while (start < results.size && start < taken.size && results[start] === taken[start]) start++
        var end = 0
        while (end < results.size - start && end < taken.size - start && results[results.size - 1 - end] === taken[taken.size - 1 - end]) end++
        var reshaped = orders !== top
        var grown = false
        for (block in blocks.values) {
            if (block.row != null && block.written.none { it.running }) block.written.clear()
        }
        val arrived = HashSet<BlockId>()
        for (at in start until results.size - end) arrived.add(results[at].id)
        for (at in start until taken.size - end) {
            val id = taken[at].id
            if (id in arrived) continue
            rows.remove(id)
            blocks.remove(id)
            if (id in _selected.value) _selected.update { it - id }
            reshaped = true
        }
        for (at in start until results.size - end) {
            val row = results[at]
            val was = rows.put(row.id, row)
            if (row.id in holes || (row.id in seen && (was == null || was.type != row.type || was.props["start"] != row.props["start"]))) {
                reshaped = true
            }
            if (was == null) grown = true
            val block = blocks.getOrPut(row.id) { Block(row.id) }
            block.read(row)
        }
        taken = results
        if (orders !== top) {
            top = orders
            order = orders.firstOrNull { it.parent == null }?.blocks.orEmpty()
            _kids.value = orders.mapNotNull { row -> row.parent?.let { it to row.blocks } }.toMap()
        }
        val first = loadedState == Loaded.None
        if (pagesState.isExhausted && loadedState != Loaded.Whole) {
            loadedState = Loaded.Whole
            grown = true
        }
        if (reshaped || first) frames = null
        if (frames == null || grown) lay()
        if (loadedState == Loaded.None) loadedState = Loaded.Prefix
        syncPhase()
        changed?.invoke()
    }

    private fun lay() {
        if (top == null) return
        val whole = loadedState == Loaded.Whole
        val resumed = frames
        val walk = resumed ?: arrayListOf(Frame(order, null, 0))
        val next = ArrayList<Entry>()
        val last = if (resumed != null) null else _entries.value.lastOrNull { it.id in rows }?.id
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
                val customStart = (row.props["start"] as? JsonPrimitive)?.doubleOrNull?.toInt()
                if (frame.number == 0) customStart ?: 1 else frame.number + 1
            } else {
                0
            }
            next.add(Entry(id, frame.parent, frame.depth, frame.number))
            if (id !in _collapsed.value) walk.add(Frame(children(id), id, frame.depth + 1))
        }
        frames = walk
        if (resumed != null) {
            if (next.isNotEmpty()) _entries.value = _entries.value + next
            return
        }
        if (!passed && missing >= 0) {
            next.subList(missing, next.size).clear()
            frames = null
        }
        if (next != _entries.value) _entries.value = next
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

    fun splitFromTitle(tail: String) {
        val currentEntries = _entries.value
        if (tail.isEmpty()) {
            val first = currentEntries.firstOrNull { it.depth == 0 }?.let { blocks[it.id] }
            if (first != null && first.type == "paragraph" && first.field.text.isEmpty()) {
                _focusTarget.value = FocusTarget.BlockAt(first.id, TextRange(0))
                return
            }
        }
        scope.launch {
            val created = intent<BlockId>("blocks:insert", inserted(null, null, "paragraph", PARAGRAPH, tail)) ?: return@launch
            seed(created, Plain("paragraph", Content(tail, emptyList()), PARAGRAPH))
            _focusTarget.value = FocusTarget.BlockAt(created, TextRange(0))
        }
    }

    private suspend fun enter(id: BlockId, row: BlockRow, at: Int, text: String) {
        if (text.isEmpty() && row.type in LISTS) {
            if ((entry(id)?.depth ?: 0) > 0) return outdent(id)
            return setNow(id, "paragraph", emptyMap())
        }
        val (type, props) = nextKind(row)
        if (isPrivate) {
            val value = value(id) ?: return
            val (head, tail) = value.content.cut(at, text)
            val kept = value.copy(content = head)
            val made = Plain(type, tail, props)
            val created = intent<BlockId>(
                "blocks:sealedSplit",
                mapOf("space" to space.raw, "id" to id.raw, "type" to type, "head" to kept.sealed(), "tail" to made.sealed()),
                hold(id, kept),
            ) ?: return
            seed(created, made)
            _focusTarget.value = FocusTarget.BlockAt(created, TextRange(0))
            return
        }
        val cut = text.codePointCount(0, minOf(at, text.length))
        val rest = marks(row.content).filter { it.to > cut }.map { it.copy(from = maxOf(it.from, cut) - cut, to = it.to - cut) }
        val args = mapOf("id" to id.raw, "at" to at.toDouble(), "next" to mapOf("type" to type, "props" to props), "base" to text)
        val created = intent<BlockId>("blocks:split", args) ?: return
        _focusTarget.value = FocusTarget.BlockAt(created, TextRange(0))
        if (rest.isNotEmpty()) edit(created, text.substring(minOf(at, text.length)), rest)
    }

    private suspend fun edit(id: BlockId, text: String, marks: List<Mark>) {
        intent<Unit?>("blocks:edit", mapOf("id" to id.raw, "content" to Content(text, marks).wire()))
    }

    private fun nextKind(row: BlockRow): Pair<String, Map<String, Any?>> =
        if (row.type in LISTS) {
            row.type to (row.props.mapValues { it.value.plain() } + if (row.type == "checkListItem") mapOf("checked" to false) else emptyMap())
        } else {
            "paragraph" to PARAGRAPH
        }

    fun backspace(block: Block) {
        val row = block.row ?: return
        scope.launch {
            if (row.type != "paragraph") return@launch setNow(block.id, "paragraph", emptyMap())
            val into = previous(block.id)
            if (into == null) {
                val tail = block.field.text.toString()
                val titleOffset = onMergeIntoTitle(tail)
                for (child in children(block.id).asReversed()) outdent(child)
                intent<Unit?>("blocks:remove", mapOf("ids" to listOf(block.id.raw)))
                _focusTarget.value = FocusTarget.TitleAt(titleOffset)
                return@launch
            }
            val at = into.field.text.length
            if (isPrivate) {
                val target = value(into.id) ?: return@launch
                val current = value(block.id) ?: return@launch
                val joined = target.copy(content = target.content.joined(current.content))
                intent<Unit?>(
                    "blocks:sealedMerge",
                    mapOf("space" to space.raw, "id" to block.id.raw, "into" to into.id.raw, "sealed" to joined.sealed()),
                    hold(into.id, joined),
                )
            } else {
                intent<Unit?>("blocks:merge", mapOf("id" to block.id.raw, "into" to into.id.raw))
            }
            _focusTarget.value = FocusTarget.BlockAt(into.id, TextRange(at))
        }
    }

    fun indent(id: BlockId) {
        scope.launch { intent<Boolean>("blocks:indent", mapOf("id" to id.raw)) }
    }

    fun outdentLater(id: BlockId) {
        scope.launch { outdent(id) }
    }

    private suspend fun outdent(id: BlockId) {
        intent<Boolean>("blocks:outdent", mapOf("id" to id.raw))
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
        if (isPrivate) {
            val (args, release) = change(block.id) { it.copy(content = it.content.marked(base, selection.min, selection.max, key, set)) } ?: return
            scope.launch { intent<Unit?>("blocks:sealedWrite", args, release) }
            return
        }
        val args = mapOf(
            "id" to block.id.raw,
            "base" to base,
            "from" to selection.min.toDouble(),
            "to" to selection.max.toDouble(),
            "key" to key,
            "value" to set?.plain(),
        )
        scope.launch { intent<Unit?>("blocks:mark", args) }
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
        scope.launch { setNow(id, type, props) }
    }

    private suspend fun setNow(id: BlockId, type: String, props: Map<String, Any?>) {
        val row = blocks[id]?.row ?: return
        val kept = row.props.mapValues { it.value.plain() }.filterKeys { it in SHARED }
        if (_focusedBlock.value == id) _heldFocus.value = id
        val next = defaults(type) + kept + props
        if (isPrivate) {
            seal(id) { Plain(type, it.content, next) }
        } else {
            intent<Unit?>("blocks:set", mapOf("id" to id.raw, "type" to type, "props" to next))
        }
    }

    fun check(id: BlockId) {
        val row = blocks[id]?.row ?: return
        val checked = (row.props["checked"] as? JsonPrimitive)?.booleanOrNull ?: false
        set(id, row.type, mapOf("checked" to !checked))
    }

    private fun slashed(id: BlockId, text: String, cursor: Int) {
        val before = text.substring(0, minOf(cursor, text.length))
        val start = before.lastIndexOf('/')
        val query = if (start >= 0) before.substring(start + 1) else null
        _slash.value = if (query != null && (start == 0 || before[start - 1].isWhitespace()) && query.none { it.isWhitespace() }) {
            Slash(id, start, query)
        } else {
            null
        }
    }

    private suspend fun convert(id: BlockId, type: String, props: Map<String, Any?>, strip: String) {
        val row = blocks[id]?.row ?: return
        val kept = row.props.mapValues { it.value.plain() }.filterKeys { it in SHARED }
        if (_focusedBlock.value == id) _heldFocus.value = id
        val next = defaults(type) + kept + props
        if (isPrivate) {
            seal(id) { Plain(type, it.content.stripped(strip), next) }
        } else {
            intent<Unit?>("blocks:convert", mapOf("id" to id.raw, "type" to type, "props" to next, "strip" to strip))
        }
    }

    fun choose(type: String, props: Map<String, Any?>) {
        val open = _slash.value ?: return
        _slash.value = null
        val block = blocks[open.id] ?: return
        val typed = block.field.text.toString()
        val end = minOf(block.field.selection.end, typed.length)
        val strip = if (open.start < end) typed.substring(open.start, end) else ""
        val from = if (open.start > 0 && typed[open.start - 1] == ' ') open.start - 1 else open.start
        if (type == "divider") {
            if (strip.isNotEmpty()) {
                block.field.edit { replace(from, end, "") }
                block.type(block.field.text.toString())
            }
            scope.launch {
                intent<BlockId>("blocks:insert", insertAfter(block.id, "divider", emptyMap(), ""))
                _focusTarget.value = FocusTarget.BlockAt(block.id, TextRange(from))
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

    private fun insertAfter(after: BlockId, type: String, props: Map<String, Any?>, text: String): Map<String, Any?> {
        val parent = entry(after)?.parent
        return inserted(parent, after, type, defaults(type) + props, text)
    }

    private fun inserted(
        parent: BlockId?,
        after: BlockId?,
        type: String,
        props: Map<String, Any?>,
        text: String,
        marked: List<Mark> = emptyList(),
    ): Map<String, Any?> {
        val base = mapOf(
            "space" to space.raw,
            "page" to page.raw,
            "parent" to parent?.raw,
            "after" to after?.raw,
            "type" to type,
        )
        return if (isPrivate) {
            base + mapOf(
                "props" to emptyMap<String, Any?>(),
                "text" to "",
                "sealed" to Plain(type, Content(text, marked), props).sealed(),
            )
        } else {
            base + mapOf("props" to props, "text" to text)
        }
    }

    fun append(type: String = "paragraph") {
        val currentEntries = _entries.value
        val last = currentEntries.lastOrNull { it.parent == null }
        val lastBlock = last?.let { blocks[it.id] }
        if (type == "paragraph" && lastBlock != null && lastBlock.type == "paragraph" && lastBlock.field.text.isEmpty()) {
            _focusTarget.value = FocusTarget.BlockAt(lastBlock.id, TextRange(0))
            return
        }
        val props = defaults(type)
        scope.launch {
            val created = intent<BlockId>("blocks:insert", inserted(null, last?.id, type, props, "")) ?: return@launch
            seed(created, Plain(type, Content("", emptyList()), props))
            _focusTarget.value = FocusTarget.BlockAt(created, TextRange(0))
        }
    }

    fun move(id: BlockId, above: Entry?, below: Entry?) {
        val (parent, after) = if (above != null && below?.parent == above.id) above.id to null else above?.parent to above?.id
        if (after == id) return
        var up = parent
        while (up != null) {
            if (up == id) return
            up = entry(up)?.parent
        }
        scope.launch {
            intent<Unit?>("blocks:move", mapOf("id" to id.raw, "parent" to parent?.raw, "after" to after?.raw))
        }
    }

    private val chosen: List<BlockId>
        get() {
            val picked = _selected.value
            return _entries.value
                .filter { entry ->
                    entry.id in picked && generateSequence(entry.parent) { parent -> entry(parent)?.parent }.none { it in picked }
                }
                .map { it.id }
        }

    fun copy(): String {
        copied = chosen.mapNotNull { blocks[it]?.row }
        return copied.joinToString("\n") { it.content.text }
    }

    fun removeSelected() {
        val ids = chosen
        _selected.value = emptySet()
        if (ids.isNotEmpty()) {
            scope.launch { intent<Unit?>("blocks:remove", mapOf("ids" to ids.map { it.raw })) }
        }
    }

    fun turnSelected(type: String, props: Map<String, Any?>) {
        val ids = chosen
        scope.launch { for (id in ids) setNow(id, type, props) }
    }

    fun paste(after: BlockId?, plain: String?) {
        val rows = copied.takeIf { it.isNotEmpty() && it.joinToString("\n") { row -> row.content.text } == plain }
            ?: plain?.split("\n")?.map { line -> BlockRow(BlockId(""), "paragraph", plainContent = BlockRow.Rich(line, emptyList())) }
            ?: return
        scope.launch {
            var previous = after ?: _entries.value.lastOrNull { it.parent == null }?.id
            val parent = previous?.let { entry(it)?.parent }
            for (row in rows) {
                val marked = marks(row.content)
                val created = intent<BlockId>(
                    "blocks:insert",
                    inserted(parent, previous, row.type, row.props.mapValues { it.value.plain() }, row.content.text, marked),
                ) ?: return@launch
                if (marked.isNotEmpty() && !isPrivate) edit(created, row.content.text, marked)
                previous = created
            }
        }
    }

    private fun token(url: String): String? =
        url.substringAfter(FILES, missingDelimiterValue = "").takeIf { url.contains(FILES) }

    fun resolve(url: String): Flow<String?> {
        val token = token(url) ?: return flowOf(url.takeIf { it.isNotEmpty() })
        return flow {
            client.subscribe<String?>("files:resolve", mapOf("token" to Uri.decode(token)))
                .collect { result -> result.onSuccess { emit(it?.takeIf { address -> address.isNotEmpty() }) } }
        }
    }

    sealed interface UploadState {
        data object Underway : UploadState

        data class Failed(val failure: Failure) : UploadState
    }

    @Stable
    inner class Upload(
        val after: BlockId?,
        val parent: BlockId?,
        val preview: ImageBitmap,
        val name: String,
        val contentType: String,
        private val bytes: ByteArray,
    ) {
        val token: String = UUID.randomUUID().toString()
        private val _state = MutableStateFlow<UploadState>(UploadState.Underway)
        val state: StateFlow<UploadState> = _state.asStateFlow()

        fun store() {
            _state.value = UploadState.Underway
            previews[FILES + Uri.encode(token)] = preview
            scope.launch {
                try {
                    client.action<String>(
                        "local/attachments:image",
                        mapOf(
                            "bytes" to bytes,
                            "contentType" to contentType,
                            "space" to space.raw,
                            "page" to page.raw,
                            "name" to name,
                            "token" to token,
                            "parent" to parent?.raw,
                            "after" to after?.raw,
                            "width" to preview.width.toDouble(),
                            "height" to preview.height.toDouble(),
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
        val at = _focusedBlock.value?.let(::entry) ?: _entries.value.lastOrNull { it.parent == null }
        val upload = Upload(at?.id, at?.parent, preview, name, contentType, bytes)
        _uploads.update { it + upload }
        upload.store()
    }

    private suspend inline fun <reified T> intent(
        name: String,
        args: Map<String, Any?>,
        noinline release: ((Boolean) -> Unit)? = null,
    ): T? {
        var applied = false
        try {
            for (block in blocks.values) block.title.settle()
            running++
            return try {
                serial.withLock { call<T>(name, args) }.also {
                    applied = true
                    _refused.value = null
                    refreshFailure()
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                _refused.value = explain(error)
                refreshFailure()
                null
            } finally {
                running--
            }
        } finally {
            release?.invoke(applied)
        }
    }

    private suspend inline fun <reified T> call(name: String, args: Map<String, Any?>): T {
        scope.launch(Dispatchers.Default) { Perf.bytes(name, args) }
        return if (name.startsWith("local/")) client.action<T>(name, args) else client.mutation<T>(name, args)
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
