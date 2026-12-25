package dev.convex.embedded.notes

import android.os.SystemClock
import sh.estifanos.convex.embedded.ClientException
import sh.estifanos.convex.embedded.ConvexClient
import sh.estifanos.convex.embedded.ConvexError
import sh.estifanos.convex.embedded.EmbeddedErrorCode
import sh.estifanos.convex.embedded.InternalError
import sh.estifanos.convex.embedded.ProtocolState
import sh.estifanos.convex.embedded.ServerError
import sh.estifanos.convex.embedded.decode
import sh.estifanos.convex.embedded.toError
import sh.estifanos.convex.embedded.wire.Paused
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

@Serializable
data class PageResult<Item>(
    val page: List<Item>,
    val isDone: Boolean,
    val continueCursor: String,
)

fun JsonElement.plain(): Any? =
    when (this) {
        JsonNull -> null
        is JsonObject -> mapValues { it.value.plain() }
        is JsonArray -> map { it.plain() }
        is JsonPrimitive -> if (isString) content else booleanOrNull ?: doubleOrNull
    }

val JsonElement.shown: String
    get() = when {
        this === JsonNull -> "—"
        this is JsonPrimitive && isString -> content
        else -> toString()
    }

sealed interface Failure {
    val message: String

    data class Said(override val message: String) : Failure

    data class Unsaid(val code: String?) : Failure {
        override val message: String
            get() = Sentences.UNSAID
    }

    val told: String
        get() = when (this) {
            is Said -> message
            is Unsaid -> "${Sentences.UNSAID}. Code: ${code ?: "none"}"
        }
}

fun describe(error: Throwable): String =
    when (error) {
        is ClientException -> describe(error.toError())
        is ServerError -> handlerMessage(error.message.orEmpty())
        is ConvexError -> {
            val decoded = runCatching { Json.parseToJsonElement(error.data) }.getOrNull()
            decoded.stringField("code") ?: decoded?.shown ?: error.data
        }
        is InternalError -> handlerMessage(error.message.orEmpty())
        else -> error.message ?: error.javaClass.simpleName
    }

fun codeOf(error: Throwable): EmbeddedErrorCode? =
    when (error) {
        is ClientException -> codeOf(error.toError())
        is ConvexError -> EmbeddedErrorCode.decode(error.data)
        else -> null
    }

fun appCode(error: Throwable): String? {
    val data = when (error) {
        is ConvexError -> error.data
        is ClientException.ConvexException -> error.data
        else -> return null
    }
    return runCatching { Json.parseToJsonElement(data) }.getOrNull().stringField("code")
}

/**
 * A thrown value as the screen says it: the application's own code, else the store's, in the words
 * `Sentences.failed` has for it (demos/notes/lib/sentences.ts), and a code it has none for only
 * under Details.
 */
fun explain(error: Throwable): Failure {
    val code = appCode(error) ?: codeOf(error)?.code
    return code?.let(Sentences.failed::get)?.let(Failure::Said) ?: Failure.Unsaid(code)
}

/** A failure of `keys.unlock`: a code that matches no unused link or recovery code of this account. */
fun unlocking(error: Throwable): Failure =
    if (codeOf(error) == EmbeddedErrorCode.INVALID_ARGUMENT) {
        Failure.Said("That code doesn’t match an unused code for this account. Check it and try again.")
    } else {
        explain(error)
    }

/** A failure to remove a member: a device that joined by link verifies who invited it first. */
fun removing(error: Throwable): Failure =
    if (codeOf(error) == EmbeddedErrorCode.UNHELD) {
        Failure.Said("This device can’t remove them yet. If you joined by a link, verify the person who invited you first. If you’re offline, try again once you’re online.")
    } else {
        explain(error)
    }

private fun handlerMessage(message: String): String {
    var text = message
    for (prefix in listOf("Uncaught ConvexError: ", "Uncaught Error: ")) text = text.removePrefix(prefix)
    return text.lineSequence().first().trim()
}

sealed interface QueryState<out Value> {
    data object Asked : QueryState<Nothing>

    data class Ready<Value>(val value: Value) : QueryState<Value>

    data class Failed(val failure: Failure, val code: EmbeddedErrorCode? = null) : QueryState<Nothing>

    val valueOrNull: Value?
        get() = when (this) {
            is Ready -> value
            Asked, is Failed -> null
        }

    val failureOrNull: Failure?
        get() = when (this) {
            is Failed -> failure
            Asked, is Ready -> null
        }

    val codeOrNull: EmbeddedErrorCode?
        get() = when (this) {
            is Failed -> code
            Asked, is Ready -> null
        }
}

class Live<Value>(
    private val scope: CoroutineScope,
    private val name: String,
    private val results: () -> Flow<Result<Value>>,
) {
    private val _state = MutableStateFlow<QueryState<Value>>(QueryState.Asked)
    val state: StateFlow<QueryState<Value>> = _state.asStateFlow()

    private var job: Job? = null
    private var watched: Long? = SystemClock.elapsedRealtimeNanos()

    /** Marks its [Pages] to read at the next transition; it reads nothing itself. */
    internal var marked: (() -> Unit)? = null

    init {
        subscribe()
    }

    val current: QueryState<Value>
        get() = _state.value

    val value: Value?
        get() = _state.value.valueOrNull

    fun reopen() {
        if (_state.value !is QueryState.Failed) return
        _state.value = QueryState.Asked
        watched = SystemClock.elapsedRealtimeNanos()
        subscribe()
        marked?.invoke()
    }

    fun close() {
        job?.cancel()
        job = null
    }

    private fun subscribe() {
        job?.cancel()
        job = scope.launch {
            results()
                .catch { settle(QueryState.Failed(explain(it), codeOf(it))) }
                .collect { result ->
                    settle(result.fold({ QueryState.Ready(it) }, { QueryState.Failed(explain(it), codeOf(it)) }))
                }
        }
    }

    private fun settle(next: QueryState<Value>) {
        watched?.let {
            watched = null
            Perf.watch(name, it)
        }
        _state.value = next
        marked?.invoke()
    }
}

inline fun <reified Value> ConvexClient.live(
    scope: CoroutineScope,
    name: String,
    args: Map<String, Any?> = emptyMap(),
): Live<Value> = Live(scope, name) { subscribe<Value>(name, args) }

sealed interface PagesState<out Item> {
    data object LoadingFirst : PagesState<Nothing>

    data class FailedFirst(val failure: Failure, val code: EmbeddedErrorCode? = null) : PagesState<Nothing>

    /** `pages`: how many pages have answered, in order, so an empty page still moves it. */
    data class Loaded<Item>(val rows: List<Item>, val tail: Tail, val pages: Int) : PagesState<Item>

    sealed interface Tail {
        data object LoadingMore : Tail

        data object CanLoadMore : Tail

        data object Exhausted : Tail

        data class FailedMore(val failure: Failure, val code: EmbeddedErrorCode? = null) : Tail

        /** A page is left to read, or is being read. */
        val ahead: Boolean
            get() = this == CanLoadMore || this == LoadingMore
    }

    val items: List<Item>
        get() = when (this) {
            is Loaded -> rows
            LoadingFirst, is FailedFirst -> emptyList()
        }

    val isExhausted: Boolean
        get() = this is Loaded && tail == Tail.Exhausted

    val failureOrNull: Failure?
        get() = when (this) {
            is FailedFirst -> failure
            is Loaded -> when (val t = tail) {
                is Tail.FailedMore -> t.failure
                else -> null
            }
            LoadingFirst -> null
        }

    val codeOrNull: EmbeddedErrorCode?
        get() = when (this) {
            is FailedFirst -> code
            is Loaded -> when (val t = tail) {
                is Tail.FailedMore -> t.code
                else -> null
            }
            LoadingFirst -> null
        }

    val broken: Boolean
        get() = this is FailedFirst || (this is Loaded && tail is Tail.FailedMore)
}

/**
 * The first [size] items of [backing], which only ever grows at its end while a prefix reads it: a
 * list that grows by a page shares the items it held, so a page landing costs its own items.
 */
class Prefix<Item> private constructor(private val backing: ArrayList<Item>, override val size: Int) : AbstractList<Item>() {
    override fun get(index: Int): Item {
        if (index !in 0 until size) throw IndexOutOfBoundsException("index $index of $size")
        return backing[index]
    }

    /** This list's first [at] items, then [more]: in place when no other list grew [backing] past this one. */
    fun cut(at: Int, more: List<Item>): Prefix<Item> {
        if (at == size && backing.size == size) {
            backing.addAll(more)
            return Prefix(backing, backing.size)
        }
        val next = ArrayList<Item>(at + more.size)
        next.addAll(subList(0, at))
        next.addAll(more)
        return of(next)
    }

    override fun equals(other: Any?): Boolean =
        (other is Prefix<*> && other.backing === backing && other.size == size) || super.equals(other)

    override fun hashCode(): Int = super.hashCode()

    companion object {
        /** [items] as a prefix, which owns it from here on. */
        fun <Item> of(items: ArrayList<Item>): Prefix<Item> = Prefix(items, items.size)

        fun <Item> empty(): Prefix<Item> = of(ArrayList())
    }
}

/**
 * A paginated query read as Convex's `usePaginatedQuery` reads one: the first page from the start,
 * each later page from the cursor the one before it continued at, and the results the in-order
 * prefix of the pages that have answered (`docs/spec/principles.yaml, Deterministic`). The results
 * are read from several subscriptions, its pages, so they are read at each transition, inside the
 * block that handed the pages their answers (docs/spec/runtime/kotlin.yaml, Transitioned).
 */
class Pages<Item>(
    scope: CoroutineScope,
    transitions: Flow<Unit>,
    private val open: (cursor: String?) -> Live<PageResult<Item>>,
) {
    private val _state = MutableStateFlow<PagesState<Item>>(PagesState.LoadingFirst)
    val state: StateFlow<PagesState<Item>> = _state.asStateFlow()

    private val pages = mutableListOf<Live<PageResult<Item>>>()
    private val taken = ArrayList<PageResult<Item>>()
    private val given = ArrayList<Int>()
    private var held = Prefix.empty<Item>()

    /** The first index of [results] a read rewrote since the last [take], null while none did. */
    private var rewrote: Int? = null

    /** Whether a page moved since the last read. */
    private var dirty = false

    private val reads = scope.launch(Dispatchers.Main.immediate) { transitions.collect { transitioned() } }

    init {
        add(null)
    }

    /** The first index of [results] a read rewrote since the last call, then none. */
    fun take(): Int {
        val at = minOf(rewrote ?: held.size, held.size)
        rewrote = null
        return at
    }

    val current: PagesState<Item>
        get() = _state.value

    val results: List<Item>
        get() = _state.value.items

    fun loadMore() {
        val last = pages.lastOrNull()?.value ?: return
        if (!last.isDone && pages.all { it.value != null }) add(last.continueCursor)
    }

    /** Asks a failed page again: the list is loading at that page until it answers. */
    fun reopen() {
        pages.forEach { it.reopen() }
        read()
    }

    fun close() {
        reads.cancel()
        pages.forEach { it.close() }
        pages.clear()
    }

    private fun add(cursor: String?) {
        pages.add(open(cursor).also { it.marked = { dirty = true } })
        read()
    }

    /** Reads the pages at a transition, only where one moved since the last read. */
    fun transitioned() {
        if (dirty) read()
    }

    /**
     * Lays the results and state from each page's answer as it stands; a read that finds every page
     * as it last read them moves nothing.
     */
    private fun read() {
        dirty = false
        val previous = held
        var first = 0
        var kept = 0
        while (first < taken.size && first < pages.size && pages[first].value === taken[first]) {
            kept += given[first]
            first++
        }
        while (taken.size > first) {
            taken.removeAt(taken.size - 1)
            given.removeAt(given.size - 1)
        }
        val tail = ArrayList<Item>()
        var missingAt = -1
        for (at in first until pages.size) {
            val result = pages[at].value
            if (result == null) {
                missingAt = at
                break
            }
            tail.addAll(result.page)
            taken.add(result)
            given.add(result.page.size)
        }
        val combined = if (tail == previous.subList(kept, previous.size)) previous else previous.cut(kept, tail)
        if (combined !== previous) rewrote = minOf(rewrote ?: kept, kept)
        held = combined
        val failed = if (missingAt >= 0) {
            when (val s = pages[missingAt].current) {
                is QueryState.Failed -> s
                else -> null
            }
        } else {
            null
        }
        val next: PagesState<Item> = when {
            missingAt == 0 && failed != null -> PagesState.FailedFirst(failed.failure, failed.code)
            missingAt == 0 -> PagesState.LoadingFirst
            failed != null -> PagesState.Loaded(combined, PagesState.Tail.FailedMore(failed.failure, failed.code), taken.size)
            missingAt > 0 -> PagesState.Loaded(combined, PagesState.Tail.LoadingMore, taken.size)
            pages.lastOrNull()?.value?.isDone == true -> PagesState.Loaded(combined, PagesState.Tail.Exhausted, taken.size)
            else -> PagesState.Loaded(combined, PagesState.Tail.CanLoadMore, taken.size)
        }
        _state.value = next
    }
}

inline fun <reified Item> ConvexClient.pages(
    scope: CoroutineScope,
    name: String,
    args: Map<String, Any?> = emptyMap(),
    numItems: Double,
): Pages<Item> =
    Pages(scope, transitionFlow) { cursor ->
        live<PageResult<Item>>(scope, name, args + ("paginationOpts" to mapOf("numItems" to numItems, "cursor" to cursor)))
    }

sealed interface SyncState {
    val unsent: Int
    val peers: Int

    data class Dialed(override val unsent: Int, override val peers: Int) : SyncState

    data class Online(override val unsent: Int, override val peers: Int) : SyncState

    data class Offline(override val unsent: Int, override val peers: Int) : SyncState

    data class Unsigned(val paused: Paused, override val unsent: Int, override val peers: Int) : SyncState

    data class Outdated(override val unsent: Int, override val peers: Int) : SyncState

    data class Stopped(
        val failure: ConvexError,
        override val unsent: Int,
        override val peers: Int,
    ) : SyncState

    val isOffline: Boolean
        get() = this is Offline

    val isOnlineIdle: Boolean
        get() = this is Online && unsent == 0
}

class Connection(
    scope: CoroutineScope,
    client: ConvexClient,
) {
    private val _state = MutableStateFlow<SyncState>(
        if (client.connectionStateFlow.value.connectionRetries > 0) SyncState.Offline(0, 0) else SyncState.Dialed(0, 0),
    )
    val state: StateFlow<SyncState> = _state.asStateFlow()

    init {
        scope.launch {
            combine(
                client.connectionStateFlow,
                client.protocolFlow,
                client.failureFlow,
                client.pausedFlow,
                // docs/spec/sync/peers.yaml, Observed
                client.peersFlow.map { it.links }.onStart { emit(0) },
            ) { conn, protocol, failure, paused, peers ->
                val unsent = conn.inflightMutations.toInt()
                when {
                    protocol != ProtocolState.CURRENT -> SyncState.Outdated(unsent, peers)
                    failure != null -> SyncState.Stopped(failure, unsent, peers)
                    // Offline, a token cannot refresh: the missing link is the cause, ahead of the sign-in wait.
                    !conn.isWebSocketConnected && (conn.hasEverConnected || conn.connectionRetries > 0) ->
                        SyncState.Offline(unsent, peers)
                    paused != null -> SyncState.Unsigned(paused, unsent, peers)
                    conn.isWebSocketConnected -> SyncState.Online(unsent, peers)
                    else -> SyncState.Dialed(unsent, peers)
                }
            }.collect { _state.value = it }
        }
    }
}
