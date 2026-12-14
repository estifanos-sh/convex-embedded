package dev.convex.embedded.notes

import android.os.SystemClock
import android.util.Log
import dev.convex.android.ClientException
import dev.convex.android.ConvexClient
import dev.convex.android.ConvexError
import dev.convex.android.EmbeddedErrorCode
import dev.convex.android.InternalError
import dev.convex.android.ProtocolState
import dev.convex.android.ServerError
import dev.convex.android.SessionState
import dev.convex.android.toError
import dev.convex.embedded.wire.Paused
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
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
            get() = "That didn’t work"
    }

    val told: String
        get() = when (this) {
            is Said -> message
            is Unsaid -> "That didn’t work. Code: ${code ?: "none"}"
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
        is ClientException.EmbeddedException -> error.code
        is ServerError -> error.code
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

fun explain(error: Throwable): Failure =
    when (appCode(error)) {
        "LOCKED" -> Failure.Said("This page is locked. Unlock it from its menu to edit it.")
        "FORBIDDEN" -> Failure.Said("You can only read this space. Ask an owner to make you an editor.")
        "NOT_FOUND" -> Failure.Said("This was deleted on another device.")
        "ALREADY_MEMBER" -> Failure.Said("They’re already a member of this space.")
        "LAST_OWNER" -> Failure.Said("A space needs an owner. Make someone else an owner first.")
        "INVALID_TAG" -> Failure.Said("A tag is 1 to 32 characters. Shorten it and try again.")
        "INVALID_NAME" -> Failure.Said("Type a name.")
        "INVALID_CODE" -> Failure.Said("That link couldn’t be made. Try again.")
        "UNAUTHENTICATED" -> Failure.Said("You’re signed out. Sign in again to continue.")
        else -> when (codeOf(error)) {
            EmbeddedErrorCode.UNHELD -> Failure.Said("This needs the internet. It works once you’re back online.")
            EmbeddedErrorCode.OFFLINE -> Failure.Said("You’re offline. Try again once you’re back online.")
            EmbeddedErrorCode.INVALID_ARGUMENT -> Failure.Said("That code isn’t for this account. Check it and try again.")
            EmbeddedErrorCode.REJECTED -> Failure.Said("The server checked it again when it arrived and turned it down.")
            EmbeddedErrorCode.INADMISSIBLE -> Failure.Said("It was larger than one save can hold.")
            EmbeddedErrorCode.REPLAY_RECLAIMED -> Failure.Said("It waited offline longer than the server keeps its place.")
            else -> Failure.Unsaid(appCode(error) ?: codeOf(error)?.code)
        }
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

    /**
     * Its `Pages`, told as the answer lands: the pages' prefix is laid in the same turn, before the
     * transition the body reads on, where a flow's collector would run a dispatch later
     * (docs/spec/runtime/kotlin.yaml, Transitioned).
     */
    internal var changed: (() -> Unit)? = null
    private var job: Job? = null
    private var watched: Long? = SystemClock.elapsedRealtimeNanos()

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
        changed?.invoke()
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

    data class Loaded<Item>(val rows: List<Item>, val tail: Tail) : PagesState<Item>

    sealed interface Tail {
        data object LoadingMore : Tail

        data object CanLoadMore : Tail

        data object Exhausted : Tail

        data class FailedMore(val failure: Failure, val code: EmbeddedErrorCode? = null) : Tail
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
 * A paginated query read as Convex's `usePaginatedQuery` reads one: the first page from the start,
 * each later page from the cursor the one before it continued at, and the results the in-order
 * prefix of the pages that have answered (`docs/spec/principles.yaml, Deterministic`).
 */
class Pages<Item>(
    private val key: (Item) -> String,
    private val open: (cursor: String?) -> Live<PageResult<Item>>,
) {
    private val _state = MutableStateFlow<PagesState<Item>>(PagesState.LoadingFirst)
    val state: StateFlow<PagesState<Item>> = _state.asStateFlow()

    private val pages = mutableListOf<Live<PageResult<Item>>>()
    private val taken = ArrayList<PageResult<Item>>()
    private val given = ArrayList<Int>()
    private val seen = HashSet<String>()
    private var reopened = false

    init {
        add(null)
    }

    val current: PagesState<Item>
        get() = _state.value

    val results: List<Item>
        get() = _state.value.items

    fun loadMore() {
        val last = pages.lastOrNull()?.value ?: return
        if (!last.isDone && pages.all { it.value != null }) add(last.continueCursor)
    }

    fun reopen() {
        if (_state.value.broken) reopened = true
        pages.forEach { it.reopen() }
    }

    fun close() {
        pages.forEach { it.close() }
        pages.clear()
    }

    private fun add(cursor: String?) {
        val page = open(cursor)
        page.changed = { read() }
        pages.add(page)
        read()
    }

    private fun read() {
        val previous = _state.value.items
        var first = 0
        var kept = 0
        while (first < taken.size && first < pages.size && pages[first].value === taken[first]) {
            kept += given[first]
            first++
        }
        for (at in kept until previous.size) seen.remove(key(previous[at]))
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
            val before = tail.size
            for (item in result.page) if (seen.add(key(item))) tail.add(item)
            taken.add(result)
            given.add(tail.size - before)
        }
        if (missingAt < 0) reopened = false
        val combined = if (tail == previous.subList(kept, previous.size)) previous else previous.subList(0, kept) + tail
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
            failed != null -> PagesState.Loaded(combined, PagesState.Tail.FailedMore(failed.failure, failed.code))
            missingAt > 0 || reopened -> PagesState.Loaded(combined, PagesState.Tail.LoadingMore)
            pages.lastOrNull()?.value?.isDone == true -> PagesState.Loaded(combined, PagesState.Tail.Exhausted)
            else -> PagesState.Loaded(combined, PagesState.Tail.CanLoadMore)
        }
        _state.value = next
    }
}

inline fun <reified Item> ConvexClient.pages(
    scope: CoroutineScope,
    name: String,
    args: Map<String, Any?> = emptyMap(),
    numItems: Double,
    noinline key: (Item) -> String,
): Pages<Item> =
    Pages(key) { cursor ->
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
        val failure: ClientException.EmbeddedException,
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
    sessionFlow: StateFlow<SessionState>,
    onOnline: () -> Unit,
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
                sessionFlow,
            ) { conn, protocol, failure, paused, session ->
                val peers = when (session) {
                    is SessionState.Open -> session.links
                    SessionState.Closed -> 0
                }
                val unsent = conn.inflightMutations.toInt()
                when {
                    protocol == ProtocolState.MISMATCHED -> SyncState.Outdated(unsent, peers)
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
        scope.launch {
            client.connectionStateFlow
                .map { it.isWebSocketConnected }
                .distinctUntilChanged()
                .filter { it }
                .collect { onOnline() }
        }
    }
}

object Perf {
    private const val TAG = "perf"

    fun bytes(name: String, args: Map<String, Any?>) {
        Log.i(TAG, "write $name ${Json.encodeToString(JsonElement.serializer(), json(args)).encodeToByteArray().size} bytes")
    }

    private fun json(value: Any?): JsonElement =
        when (value) {
            null -> JsonNull
            is JsonElement -> value
            is Map<*, *> -> JsonObject(value.entries.associate { it.key.toString() to json(it.value) })
            is List<*> -> JsonArray(value.map(::json))
            is Boolean -> JsonPrimitive(value)
            is Number -> JsonPrimitive(value)
            else -> JsonPrimitive(value.toString())
        }

    fun watch(name: String, since: Long) {
        Log.i(TAG, "watch $name ${"%.2f".format((SystemClock.elapsedRealtimeNanos() - since) / 1e6)} ms")
    }
}
