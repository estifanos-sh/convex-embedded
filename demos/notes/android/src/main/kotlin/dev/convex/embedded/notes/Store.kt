package dev.convex.embedded.notes

import android.os.SystemClock
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.neverEqualPolicy
import androidx.compose.runtime.setValue
import dev.convex.android.ClientException
import dev.convex.android.ConvexClient
import dev.convex.android.ConvexError
import dev.convex.android.EmbeddedErrorCode
import dev.convex.android.Float64
import dev.convex.android.InternalError
import dev.convex.android.ProtocolState
import dev.convex.android.ServerError
import dev.convex.android.toError
import java.util.PriorityQueue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.launch
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

/** One page of a paginated query. */
@Serializable
data class PageResult<Item>(
    val page: List<Item>,
    val isDone: Boolean,
    val continueCursor: String,
)

/** A `v.any()` value as the client's arguments take it: maps, lists, strings, numbers, booleans and null. */
fun JsonElement.plain(): Any? =
    when (this) {
        JsonNull -> null
        is JsonObject -> mapValues { it.value.plain() }
        is JsonArray -> map { it.plain() }
        is JsonPrimitive -> if (isString) content else booleanOrNull ?: doubleOrNull
    }

/** The value as a person reads it: text as it is, anything else as its JSON. */
val JsonElement.shown: String
    get() = when {
        this === JsonNull -> "—"
        this is JsonPrimitive && isString -> content
        else -> toString()
    }

/**
 * A failure as a screen shows it: the demo's own sentence for a code it has copy for ([explain]),
 * else "That didn’t work" with the code under Details. The library's message is the drill's and
 * the log's ([describe]), never a screen's.
 */
sealed interface Failure {
    val message: String

    data class Said(override val message: String) : Failure

    data class Unsaid(val code: String?) : Failure {
        override val message: String
            get() = "That didn’t work"
    }

    /** The line a snackbar shows, which has no room for Details: the sentence, else the code after it. */
    val told: String
        get() = when (this) {
            is Said -> message
            is Unsaid -> "That didn’t work. Code: ${code ?: "none"}"
        }
}

/**
 * A failure as the drill's log and the developer read it, the library's message included; a
 * screen shows [Failure] instead. A query's subscription that cannot start fails its flow with the
 * client's own exception, read as the error a call would throw for it.
 */
fun describe(error: Throwable): String =
    when (error) {
        is ClientException -> describe(error.toError())
        is ServerError -> handlerMessage(error.message.orEmpty())
        is ConvexError -> {
            val decoded = runCatching { Json.parseToJsonElement(error.data) }.getOrNull()
            val code = (decoded as? JsonObject)?.get("code")
            if (code is JsonPrimitive && code.isString) code.content else decoded?.shown ?: error.data
        }
        is InternalError -> handlerMessage(error.message.orEmpty())
        else -> error.message ?: error.javaClass.simpleName
    }

/** The Convex Embedded code [error] carries, if any. */
fun codeOf(error: Throwable): EmbeddedErrorCode? =
    when (error) {
        is ClientException.EmbeddedException -> error.code
        is ServerError -> error.code
        else -> null
    }

/** A handler's `ConvexError` code (`{ code: "LOCKED" }`), if it threw one. */
fun appCode(error: Throwable): String? {
    val data = (error as? ConvexError)?.data ?: (error as? ClientException.ConvexException)?.data ?: return null
    val decoded = runCatching { Json.parseToJsonElement(data) }.getOrNull()
    return ((decoded as? JsonObject)?.get("code") as? JsonPrimitive)?.takeIf { it.isString }?.content
}

/** A handler's error message without the `Uncaught Error:` prefix and stack Convex adds to it. */
private fun handlerMessage(message: String): String {
    var text = message
    for (prefix in listOf("Uncaught ConvexError: ", "Uncaught Error: ")) text = text.removePrefix(prefix)
    return text.lineSequence().first().trim()
}

/**
 * A query held for as long as this lives: loading until its first answer lands, then each answer
 * the device's store delivers.
 */
class Live<Value>(
    private val scope: CoroutineScope,
    private val name: String,
    private val results: () -> Flow<Result<Value>>,
) {
    sealed interface State<out Value> {
        data object Unloaded : State<Nothing>

        data class Ready<Value>(val value: Value) : State<Value>

        data class Failed(val failure: Failure, val code: EmbeddedErrorCode? = null) : State<Nothing>
    }

    var state: State<Value> by mutableStateOf<State<Value>>(State.Unloaded)
        private set
    var changed: (() -> Unit)? = null
    private var job: Job? = null
    private var watched: Long? = SystemClock.elapsedRealtimeNanos()

    init {
        subscribe()
    }

    val value: Value?
        get() = (state as? State.Ready)?.value

    val failure: Failure?
        get() = (state as? State.Failed)?.failure

    /** The typed code the query failed with, when it carries one. */
    val code: EmbeddedErrorCode?
        get() = (state as? State.Failed)?.code

    /**
     * Holds the query again after it failed: what made it fail (a field the device held only as a
     * manifest while offline) may be gone once the link is back. A query still holding answers is
     * left as it is.
     */
    fun reopen() {
        if (failure == null) return
        state = State.Unloaded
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
                .catch { settle(State.Failed(explain(it), codeOf(it))) }
                .collect { result ->
                    settle(result.fold({ State.Ready(it) }, { State.Failed(explain(it), codeOf(it)) }))
                }
        }
    }

    private fun settle(next: State<Value>) {
        watched?.let {
            watched = null
            Perf.watch(name, it)
        }
        // An answer equal to the one held is not news: assigning it would recompose every reader.
        if (next != state) state = next
        changed?.invoke()
    }
}

/** Holds the query [name] with [args] for as long as the returned [Live] lives. */
inline fun <reified Value> ConvexClient.live(
    scope: CoroutineScope,
    name: String,
    args: Map<String, Any?> = emptyMap(),
): Live<Value> = Live(scope, name) { subscribe<Value>(name, args) }

/**
 * A paginated query read as Convex's `usePaginatedQuery` reads one: the first page from the start,
 * each later page from the cursor the one before it continued at, and the results the in-order
 * prefix of the pages that have answered.
 */
class Pages<Item>(
    private val key: (Item) -> String,
    private val open: (cursor: String?) -> Live<PageResult<Item>>,
) {
    enum class Status { LoadingFirstPage, CanLoadMore, LoadingMore, Exhausted }

    /**
     * `first`: the page not answered is the first. A failed page, its message and code together,
     * or one held again after a failure until every page answered, stops [results] short of rows
     * already taken (`docs/spec/principles.yaml, Deterministic`).
     */
    private sealed interface State {
        data class Unanswered(val first: Boolean) : State

        data class Failed(val failed: Live.State.Failed, val first: Boolean) : State

        data class Reopened(val first: Boolean) : State

        data object CanLoadMore : State

        data object Exhausted : State
    }

    var results: List<Item> by mutableStateOf(emptyList())
        private set
    private var state: State by mutableStateOf(State.Unanswered(true))

    val status: Status
        get() = when (val now = state) {
            is State.Unanswered -> if (now.first) Status.LoadingFirstPage else Status.LoadingMore
            is State.Failed -> if (now.first) Status.LoadingFirstPage else Status.LoadingMore
            is State.Reopened -> if (now.first) Status.LoadingFirstPage else Status.LoadingMore
            State.CanLoadMore -> Status.CanLoadMore
            State.Exhausted -> Status.Exhausted
        }

    /** The failure of the page the results stop at, its message and code together. */
    val failed: Live.State.Failed?
        get() = (state as? State.Failed)?.failed
    val failure: Failure?
        get() = failed?.failure
    val code: EmbeddedErrorCode?
        get() = failed?.code

    /** A page that answered has failed or is being held again: [results] stop short of rows already taken. */
    val broken: Boolean
        get() = state is State.Failed || state is State.Reopened
    var changed: (() -> Unit)? = null
    private val pages = mutableListOf<Live<PageResult<Item>>>()

    /** Each page's answer as last taken, compared by identity: [Live] keeps the answer it holds when an equal one lands. */
    private val taken = ArrayList<PageResult<Item>>()
    private val given = ArrayList<Int>()
    private val seen = HashSet<String>()

    init {
        add(null)
    }

    /** Asks for the page after the last one, once that one has answered and more remain. */
    fun loadMore() {
        val last = pages.lastOrNull()?.value ?: return
        if (!last.isDone) add(last.continueCursor)
    }

    fun reopen() {
        (state as? State.Failed)?.let { state = State.Reopened(it.first) }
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
        var first = 0
        var kept = 0
        while (first < taken.size && first < pages.size && pages[first].value === taken[first]) {
            kept += given[first]
            first++
        }
        for (at in kept until results.size) seen.remove(key(results[at]))
        while (taken.size > first) {
            taken.removeAt(taken.size - 1)
            given.removeAt(given.size - 1)
        }
        val tail = ArrayList<Item>()
        var loading = false
        for (at in first until pages.size) {
            val result = pages[at].value
            if (result == null) {
                loading = true
                break
            }
            val before = tail.size
            for (item in result.page) if (seen.add(key(item))) tail.add(item)
            taken.add(result)
            given.add(tail.size - before)
        }
        val failed = pages.firstOrNull { it.value == null }?.state as? Live.State.Failed
        val atStart = pages.firstOrNull()?.value == null
        val next = when {
            failed != null -> State.Failed(failed, atStart)
            loading && state is State.Reopened -> State.Reopened(atStart)
            loading -> State.Unanswered(atStart)
            pages.lastOrNull()?.value?.isDone == true -> State.Exhausted
            else -> State.CanLoadMore
        }
        if (tail != results.subList(kept, results.size)) results = results.subList(0, kept) + tail
        if (next != state) state = next
        changed?.invoke()
    }
}

/** Reads the paginated query [name] with [args], [numItems] a page. */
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

/**
 * Where the replication socket stands, never yet open, open, or closed after it was, and whether a
 * write is in flight, as the Expo demo reads Convex's `ConnectionState`. A client with no deployment
 * never connects, and no fact of that state says so: it is offline from the start.
 */
class Connection(scope: CoroutineScope, client: ConvexClient, deployed: Boolean) {
    enum class Link { Unopened, Online, Offline }

    var link: Link by mutableStateOf(if (deployed) Link.Unopened else Link.Offline)
        private set

    /** A write the deployment has not settled, sent or not. */
    val pending: Boolean
        get() = unsent > 0

    /** How many writes the deployment has yet to settle. */
    var unsent: Int by mutableStateOf(0)
        private set

    /** The deployment is of another wire contract, so syncing waits for an update of this app. */
    var outdated: Boolean by mutableStateOf(false)
        private set

    /** What sync stopped by, until the network returns or the app starts again (`failureFlow`). */
    var failure: ClientException.EmbeddedException? by mutableStateOf(null)
        private set

    /** Told each time the socket opens. */
    var opened: (() -> Unit)? = null

    init {
        scope.launch {
            client.connectionStateFlow.collect { state ->
                val next = when {
                    state.isWebSocketConnected -> Link.Online
                    !deployed || state.hasEverConnected || state.connectionRetries > 0 -> Link.Offline
                    else -> Link.Unopened
                }
                val opening = next == Link.Online && link != Link.Online
                link = next
                unsent = state.inflightMutations.toInt()
                if (opening) opened?.invoke()
            }
        }
        scope.launch {
            client.protocolFlow.collect { outdated = it == ProtocolState.MISMATCHED }
        }
        scope.launch {
            client.failureFlow.collect { failure = it }
        }
    }
}

/** The latencies the demo shows: each a span between two events the app saw, never a timer. */
class Perf {
    enum class Kind(val label: String) {
        List("list"),
        Online("online"),
        Open("open"),
        Keystroke("key→commit"),
        Search("search"),
        Update("write→list"),
    }

    /**
     * One kind's spans: every one for the summary, and the running median the readout shows each
     * frame, held in two heaps so a span costs a logarithm, never a sort of all before it.
     */
    private class Samples {
        val all = ArrayList<Double>()
        private val lower = PriorityQueue<Double>(reverseOrder())
        private val upper = PriorityQueue<Double>()
        var last by mutableStateOf<Double?>(null, neverEqualPolicy())

        val median: Double?
            get() = last?.let { upper.peek() }

        fun add(ms: Double) {
            all.add(ms)
            if (upper.isEmpty() || ms >= upper.peek()) upper.add(ms) else lower.add(ms)
            if (upper.size > lower.size + 1) lower.add(upper.poll()) else if (lower.size > upper.size) upper.add(lower.poll())
            last = ms
        }
    }

    private val samples = Kind.entries.associateWith { Samples() }
    val launched = SystemClock.elapsedRealtimeNanos()

    fun record(kind: Kind, since: Long) {
        val ms = (SystemClock.elapsedRealtimeNanos() - since) / 1e6
        samples.getValue(kind).add(ms)
        Log.i(TAG, "perf ${kind.label} ${"%.2f".format(ms)} ms")
    }

    fun last(kind: Kind): Double? = samples.getValue(kind).last

    fun median(kind: Kind): Double? = samples.getValue(kind).median

    fun summary(): String =
        Kind.entries.mapNotNull { kind ->
            val values = samples.getValue(kind).all.sorted().takeIf { it.isNotEmpty() } ?: return@mapNotNull null
            val at = { fraction: Double -> values[minOf(values.size - 1, (values.size * fraction).toInt())] }
            "%s n=%d median=%.2f p95=%.2f".format(kind.label, values.size, at(0.5), at(0.95))
        }.joinToString("; ")

    fun report() {
        Log.i(TAG, "perf summary ${summary()}")
    }

    companion object {
        private const val TAG = "perf"

        /** A write's arguments as JSON, the size it crosses at: logged only, per function name. */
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

        /** A query's first answer, from its watch: logged only, per query name. */
        fun watch(name: String, since: Long) {
            Log.i(TAG, "watch $name ${"%.2f".format((SystemClock.elapsedRealtimeNanos() - since) / 1e6)} ms")
        }
    }
}
