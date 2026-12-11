package dev.convex.android

import dev.convex.embedded.Deployment
import dev.convex.embedded.Device
import dev.convex.embedded.Taken
import dev.convex.embedded.StoreFailure
import dev.convex.embedded.TokenSource
import dev.convex.embedded.Follower
import dev.convex.embedded.host.Native
import dev.convex.embedded.platform.NetworkMonitor
import dev.convex.embedded.wire.CallKind
import dev.convex.embedded.wire.CoreAnswer
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.Failure
import dev.convex.embedded.wire.KeysReport
import dev.convex.embedded.wire.Value
import dev.convex.embedded.wire.WireException
import dev.convex.embedded.wire.WireFailure
import dev.convex.embedded.wire.Writer
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.completeWith
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * The client [ConvexClient] marshals to, over this device's store: queries, mutations and actions
 * run in the core on the device against its durable store, and replicate with the deployment named
 * by [deploymentUrl]. An empty [deploymentUrl] is a device with no deployment, which runs only its
 * device-only functions.
 *
 * The store opens on the first call, as the deployment's client connects on its first.
 *
 * @param clientId the `Convex-Client` header the replication socket sends
 * @param webSocketStateSubscriber told of each change of the replication socket's state, from the
 *   first call on
 * @param store the store to open; by default the application's own
 */
class MobileConvexClient(
    private val deploymentUrl: String,
    private val clientId: String,
    private val webSocketStateSubscriber: WebSocketStateSubscriber?,
    private val store: EmbeddedStore = EmbeddedStore.default(),
    private val exporter: SpanExporter? = null,
) : MobileConvexClientInterface {
    private val opening = Mutex()
    /** The landing this client was last handed, which its mutations name (docs/spec/fields/base.yaml, Device). */
    private val taken = Taken()
    /**
     * Where the client's device stands, changed under [opening] alone: not opened yet, open, or
     * fenced by the close that `done` ends, which every later close awaits
     * (docs/spec/storage/close.md, Settled).
     */
    @Volatile
    private var phase: Phase = Phase.Idle

    private sealed interface Phase {
        data object Idle : Phase

        data class Open(val device: Device, val monitor: NetworkMonitor?) : Phase

        data class Fenced(val done: Deferred<Unit>) : Phase
    }

    private suspend fun opened(): Device = opening.withLock {
        when (val now = phase) {
            is Phase.Fenced -> throw coded("EMBEDDED_CLOSED", "method called after shutdown began")
            is Phase.Open -> now.device
            Phase.Idle -> open().also { phase = it }.device
        }
    }

    /**
     * Runs [block] on the device's thread, the first call opening the device off the caller's
     * thread on its way there: no step of the open, nor the first call itself, waits on the frames
     * a main thread is drawing.
     */
    private suspend fun <T> hosted(block: suspend (Device) -> T): T {
        val held = (phase as? Phase.Open)?.device
        if (held != null) return on(held, block)
        return withContext(Dispatchers.IO) { on(opened(), block) }
    }

    /**
     * A device closed after the caller took it has shut its thread: the dispatch is rejected and
     * cancels the call, which the caller, still running, is told is a call after close.
     */
    private suspend fun <T> on(device: Device, block: suspend (Device) -> T): T =
        try {
            withContext(device.host) { block(device) }
        } catch (error: CancellationException) {
            currentCoroutineContext().ensureActive()
            if (phase is Phase.Fenced) throw coded("EMBEDDED_CLOSED", "method called after shutdown began")
            throw error
        }

    private suspend fun open(): Phase.Open {
        val deployment = deploymentUrl.takeIf { it.isNotEmpty() }?.let { Deployment(it, clientId) }
        val opened = try {
            Device.open(store, deployment, taken, exporter)
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
        webSocketStateSubscriber?.let { subscriber ->
            var connected = false
            var state: ConnectionState? = null
            var protocolState = ProtocolState.CURRENT
            var ended: Failure? = null
            val connection = subscriber as? ConnectionStateSubscriber
            withContext(opened.host) {
                opened.onStatus = { status ->
                    if (connection != null) {
                        val next = ConnectionState(
                            hasInflightRequests = status.hasInflightRequests,
                            isWebSocketConnected = status.isWebSocketConnected,
                            timeOfOldestInflightRequest = status.timeOfOldestInflightRequest
                                ?.let { java.time.Instant.ofEpochMilli(it.toLong()) },
                            hasEverConnected = status.hasEverConnected,
                            connectionCount = status.connectionCount,
                            connectionRetries = status.connectionRetries,
                            inflightMutations = status.inflightMutations,
                            inflightActions = status.inflightActions,
                        )
                        if (next != state) {
                            state = next
                            connection.onConnectionStateChange(next)
                        }
                        val protocolNext = if (status.mismatched) ProtocolState.MISMATCHED else ProtocolState.CURRENT
                        if (protocolNext != protocolState) {
                            protocolState = protocolNext
                            connection.onProtocolChange(protocolNext)
                        }
                        if (status.ended != ended) {
                            ended = status.ended
                            connection.onFailureChange(status.ended?.let { coded(it.code ?: "EMBEDDED_REPLICATION", it.message, it.refusal) })
                        }
                    }
                    if (status.isWebSocketConnected != connected) {
                        connected = status.isWebSocketConnected
                        subscriber.onStateChange(if (connected) WebSocketState.CONNECTED else WebSocketState.CONNECTING)
                    }
                }
            }
        }
        val monitor = deployment?.let {
            NetworkMonitor(EmbeddedContext.application) { online ->
                opened.scope.launch { opened.give(CoreInput.Network(online)) }
            }.also { it.start() }
        }
        return Phase.Open(opened, monitor)
    }

    /** Runs the query [name] once, on the device or the deployment where it is placed. */
    override suspend fun query(name: String, args: Map<String, String>): String =
        run(CallKind.Query, name, args).json(64)

    /**
     * Runs the mutation [name]: a replicated or device-only one answers once committed to the
     * store's file, online or offline; a plain Convex one once the deployment answers.
     */
    override suspend fun mutation(name: String, args: Map<String, String>): String =
        run(CallKind.Mutation, name, args).json(64)

    /**
     * Runs the action [name]: a device-only one on the device, a Convex one on the deployment, once,
     * failing `EMBEDDED_OFFLINE` when it cannot be reached.
     */
    override suspend fun action(name: String, args: Map<String, String>): String =
        run(CallKind.Action, name, args).json(64)

    /**
     * Holds the query [name] for [subscriber]: online, its first result is the deployment's copy,
     * and nothing is delivered until it lands; offline, results come from the store.
     */
    override suspend fun subscribe(
        name: String,
        args: Map<String, String>,
        subscriber: QuerySubscriber,
    ): SubscriptionHandle {
        return hosted { device ->
            val request = encode(args)
            val watch = device.watch(Watcher(subscriber)) { id ->
                CoreInput.Watch(
                    watch = id,
                    provider = device.identity.current,
                    request = device.request(CallKind.Query, name, request, null),
                    hosted = device.deployment != null,
                )
            }
            object : SubscriptionHandle(NoPointer) {
                override fun cancel() {
                    device.scope.launch { device.unwatch(watch) }
                }
            }
        }
    }

    /**
     * Authenticates every call made after it with [token], or as no one when it is null; the device
     * keeps each identity's rows and writes apart.
     */
    override suspend fun setAuth(token: String?) {
        install(token?.let { held -> TokenSource { held } })
    }

    /**
     * Authenticates every call made after it with the tokens [provider] fetches, asked again with
     * `forceRefresh` when the deployment needs a fresh one, or as no one when it is null.
     */
    override suspend fun setAuthCallback(provider: AuthTokenProvider?) {
        install(provider?.let { held -> TokenSource { refresh -> held.fetchToken(refresh) } })
    }

    private suspend fun install(source: TokenSource?) {
        try {
            hosted { device -> device.identity.install(source) }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
    }

    /**
     * Drops the stored rows of the signed-in user, or of the signed-out partition when no one is
     * signed in: their tables, field copies and ids. Writes not yet sent stay in the outbox and
     * sync when the deployment is reachable; nothing is lost. Other users' partitions are untouched.
     */
    override suspend fun clear() {
        try {
            hosted { device -> device.clear() }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
    }

    /**
     * Opens one handle of the store's session, or closes one, answered once the core took it, with
     * the device the store runs on (docs/spec/sync/peers.yaml, Members).
     */
    internal suspend fun share(open: Boolean): Device =
        try {
            hosted { device ->
                device.ask { CoreInput.Session(it, open) }
                device
            }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }

    /**
     * The rooms of the core's `peers` report, each one it sends while collected: the core walks the
     * report only while a collector observes it (docs/spec/sync/peers.yaml, Observed).
     */
    internal fun peers(): Flow<List<PeerRoom>> = flow {
        val device = try {
            hosted { it }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
        device.report(Device.Report.Peers, true)
        try {
            emitAll(device.rooms.filterNotNull())
        } finally {
            device.report(Device.Report.Peers, false)
        }
    }

    /** docs/spec/sync/peers.yaml, Observed */
    internal fun keys(): Flow<KeysReport> = flow {
        val device = try {
            hosted { it }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
        device.report(Device.Report.Keys, true)
        try {
            emitAll(device.keys.filterNotNull())
        } finally {
            device.report(Device.Report.Keys, false)
        }
    }

    /** Returns once every write committed before it is durable on the device, surviving a power cut. */
    override suspend fun flush() {
        try {
            hosted { device -> device.flush() }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
    }

    /**
     * Closes the store once every write is durable and ends replication; the store settles every
     * call in flight as it closes, and a later call fails `EMBEDDED_CLOSED`.
     */
    override suspend fun close() {
        val begun = CompletableDeferred<Unit>()
        val was = opening.withLock { phase.also { if (it !is Phase.Fenced) phase = Phase.Fenced(begun) } }
        val done = when (was) {
            is Phase.Fenced -> was.done
            Phase.Idle -> begun.apply { complete(Unit) }
            is Phase.Open -> begun.apply {
                was.monitor?.stop()
                withContext(NonCancellable) { completeWith(runCatching { was.device.close() }) }
            }
        }
        try {
            done.await()
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        } finally {
            taken.close()
        }
    }

    /** The result of the call [name], read into the tree the application's decoder reads. */
    internal suspend fun run(kind: CallKind, name: String, args: Map<String, String>): JsonElement {
        val landed = if (kind == CallKind.Mutation) taken.make() else null
        var opened = false
        try {
            return hosted { device ->
                val request = device.request(kind, name, encode(args), landed)
                val (call, answered) = device.open { id -> CoreInput.Call(id, request) }
                opened = true
                val answer = try {
                    answered.await()
                } catch (error: CancellationException) {
                    device.abandon(call)
                    throw error
                } catch (error: Exception) {
                    throw failure(error)
                } finally {
                    device.settled(call)
                }
                value(answer)
            }
        } finally {
            if (kind == CallKind.Mutation && !opened) taken.unmake()
        }
    }

    private class Watcher(private val subscriber: QuerySubscriber) : Follower {
        /** docs/spec/queries/watches.yaml, Unheld */
        private sealed interface Hold {
            object None : Hold

            object Awaited : Hold

            class Held(val tree: JsonElement, val memo: Memo) : Hold
        }

        private var hold: Hold = Hold.None
        private var spelled = 16

        override fun publish(publication: Publication, unheld: () -> Unit): (() -> Unit)? {
            val was = hold
            hold = Hold.None
            val answer = publication.answer
            if (publication.edits != null) {
                val node = (was as? Hold.Held)?.let { publication.landing(it.tree) }
                if (was is Hold.Held && node != null) {
                    was.memo.replay(node.landing)
                    return landed(node.tree, was.memo, publication)
                }
                if (was !is Hold.Awaited) unheld()
                hold = Hold.Awaited
                return null
            }
            return try {
                when {
                    answer is CoreAnswer.Returned -> landed(publication.whole(answer.value), Memo(), publication)
                    answer is CoreAnswer.Threw -> deliver(failed(answer.failure))
                    answer is CoreAnswer.Failed -> deliver(Held.Error(text(answer.failure), null, answer.failure.code, answer.failure.refusal))
                    else -> null
                }
            } catch (error: Exception) {
                val failure = failure(error)
                val coded = failure as? ClientException.EmbeddedException
                deliver(Held.Error(coded?.msg ?: failure.message ?: "", null, coded?.code?.code, coded?.refusal))
            }
        }

        private fun landed(node: JsonElement, memo: Memo, publication: Publication): () -> Unit {
            hold = Hold.Held(node, memo)
            val typed = subscriber as? TypedSubscriber ?: return deliver(Held.Data(publication.json(node, spelled).also { spelled = it.length }))
            return typed.decoded(node, memo)
        }

        private fun deliver(held: Held): () -> Unit {
            val typed = subscriber as? TypedSubscriber
            return when (held) {
                is Held.Data -> { { subscriber.onUpdate(held.json) } }
                is Held.Error -> {
                    if (held.data == null && held.code != null && typed != null) {
                        val error = coded(held.code, held.message, held.refusal)
                        ({ typed.onEmbeddedError(error) })
                    } else {
                        ({ subscriber.onError(held.message, held.data) })
                    }
                }
            }
        }
    }

    private sealed interface Held {
        data class Data(val json: String) : Held

        data class Error(val message: String, val data: String?, val code: String? = null, val refusal: String? = null) : Held
    }

    private companion object {
        /** The arguments' value encoding: one object of the JSON text of each, read by the core. */
        fun encode(args: Map<String, String>): ByteArray {
            val text = StringBuilder("{")
            for ((name, json) in args) {
                if (text.length > 1) text.append(',')
                text.append(JsonPrimitive(name)).append(':').append(json)
            }
            return try {
                Native.jsonRead(text.append('}').toString())
            } catch (error: Exception) {
                throw failure(error)
            }
        }

        /** The Convex JSON of the value `bytes` encodes. */
        fun json(bytes: ByteArray): String = values(bytes).json(bytes.size + (bytes.size shr 1))

        fun json(value: Value): String = json(Writer().also { it.value(value) }.finish())

        /** The exception for `message` under `code`: the typed one a coded failure is, plain for none. */
        fun coded(code: String, message: String, refusal: String? = null): ClientException.EmbeddedException =
            ClientException.EmbeddedException(message, EmbeddedErrorCode.of(code), refusal)

        /** A failure as the message the official SDK's exceptions carry: its words alone, as the deployment's own error message reads. */
        fun text(failure: Failure): String = failure.message

        /** What a handler threw: a `ConvexError`'s data, or a typed error's message. */
        fun failed(failure: Failure): Held {
            val data = failure.data ?: return Held.Error(text(failure), null, failure.code, failure.refusal)
            val json = json(data)
            return Held.Error((data as? Value.Str)?.value ?: json, json)
        }

        fun value(answer: CoreAnswer): JsonElement =
            when (answer) {
                is CoreAnswer.Returned -> values(answer.value)
                is CoreAnswer.Threw -> throw exception(failed(answer.failure))
                is CoreAnswer.Left ->
                    throw coded("EMBEDDED_RUNTIME", "The store moved to another identity partition while this work ran; it was not applied.")
                else -> throw coded("EMBEDDED_INVARIANT", "the core answered another call")
            }

        fun exception(held: Held): ClientException =
            when (held) {
                is Held.Error ->
                    when {
                        held.data != null -> ClientException.ConvexException(held.data)
                        held.code != null -> coded(held.code, held.message, held.refusal)
                        else -> ClientException.ServerException(held.message)
                    }
                is Held.Data -> ClientException.InternalException("a thrown call held data")
            }

        fun internal(failure: Failure): ClientException =
            failure.code?.let { coded(it, failure.message, failure.refusal) } ?: ClientException.InternalException(failure.message)

        fun failure(error: Exception): ClientException =
            when (error) {
                is ClientException -> error
                is StoreFailure -> internal(error.failure)
                is WireFailure -> internal(error.failure)
                is WireException -> coded("EMBEDDED_INVALID_ARGUMENT", error.message ?: "invalid value")
                is IllegalStateException -> internal(StoreFailure.bridge(error.message ?: "the native call failed").failure)
                else -> ClientException.InternalException(error.message ?: error.javaClass.simpleName)
            }
    }
}
