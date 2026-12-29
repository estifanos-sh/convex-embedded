package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.Deployment
import sh.estifanos.convex.embedded.Device
import sh.estifanos.convex.embedded.Taken
import sh.estifanos.convex.embedded.StoreFailure
import sh.estifanos.convex.embedded.TokenSource
import sh.estifanos.convex.embedded.Follower
import sh.estifanos.convex.embedded.host.Native
import sh.estifanos.convex.embedded.platform.NetworkMonitor
import sh.estifanos.convex.embedded.wire.CallKind
import sh.estifanos.convex.embedded.wire.CoreAnswer
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.Failure
import sh.estifanos.convex.embedded.wire.KeysReport
import sh.estifanos.convex.embedded.wire.Paused
import sh.estifanos.convex.embedded.wire.Status
import sh.estifanos.convex.embedded.wire.Value
import sh.estifanos.convex.embedded.wire.WireException
import sh.estifanos.convex.embedded.wire.WireFailure
import sh.estifanos.convex.embedded.wire.Writer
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

/// docs/spec/runtime/kotlin.yaml, Placed, First, Marshalled
class MobileConvexClient(
    private val deploymentUrl: String,
    private val clientId: String,
    private val webSocketStateSubscriber: WebSocketStateSubscriber?,
    private val store: EmbeddedStore = EmbeddedStore.default(),
    private val exporter: SpanExporter? = null,
) : MobileConvexClientInterface {
    private val opening = Mutex()
    /// docs/spec/fields/base.yaml, Device
    private val taken = Taken()
    /// docs/spec/runtime/kotlin.yaml, Closed
    @Volatile
    private var phase: Phase = Phase.Idle

    private sealed interface Phase {
        data object Idle : Phase

        data class Open(val device: Device, val monitor: NetworkMonitor?) : Phase

        data class Fenced(val done: Deferred<Unit>) : Phase
    }

    /// docs/spec/runtime/client.yaml, Persisted; docs/spec/patterns.yaml, Readable
    private val local = webSocketStateSubscriber as? ConnectionStateSubscriber

    private suspend fun opened(): Device = opening.withLock {
        when (val now = phase) {
            is Phase.Fenced -> throw coded("EMBEDDED_CLOSED", "method called after shutdown began")
            is Phase.Open -> now.device
            Phase.Idle -> {
                local?.onLocalChange(LocalState.Unopened)
                val open = try {
                    open()
                } catch (error: CancellationException) {
                    local?.onLocalChange(LocalState.Idle)
                    throw error
                } catch (error: Exception) {
                    local?.onLocalChange(LocalState.Failed(failure(error)))
                    throw error
                }
                phase = open
                local?.onLocalChange(LocalState.Ready(persisted = true))
                open.device
            }
        }
    }

    /// docs/spec/patterns.yaml, Readable; docs/spec/runtime/kotlin.yaml, Closed
    private suspend fun ended(device: Device, error: StoreFailure) {
        opening.withLock {
            if ((phase as? Phase.Open)?.device === device) local?.onLocalChange(LocalState.Failed(internal(error.failure)))
        }
    }

    /// docs/spec/runtime/kotlin.yaml, First, Serial
    private suspend fun <T> hosted(block: suspend (Device) -> T): T {
        val held = (phase as? Phase.Open)?.device
        if (held != null) return on(held, block)
        return withContext(Dispatchers.IO) { on(opened(), block) }
    }

    /// docs/spec/runtime/kotlin.yaml, Serial, Closed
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
            val observed = Observed(subscriber)
            withContext(opened.host) {
                opened.onStatus = observed::report
            }
        }
        withContext(opened.host) {
            opened.onEnded = { error -> opened.scope.launch { ended(opened, error) } }
        }
        val monitor = deployment?.let {
            NetworkMonitor(EmbeddedContext.application) { online ->
                opened.scope.launch { opened.give(CoreInput.Network(online)) }
            }.also { it.start() }
        }
        return Phase.Open(opened, monitor)
    }

    /// docs/spec/runtime/kotlin.yaml, Placed
    override suspend fun query(name: String, args: Map<String, String>): String =
        run(CallKind.Query, name, args).json(64)

    /// docs/spec/mutations/optimistic.yaml, Plain
    internal val optimism: Optimism get() = taken.optimism

    /// docs/spec/runtime/kotlin.yaml, Placed
    override suspend fun mutation(name: String, args: Map<String, String>): String =
        run(CallKind.Mutation, name, args).json(64)

    /// docs/spec/runtime/kotlin.yaml, Placed, Optimistic; docs/spec/mutations/optimistic.yaml, Native
    override suspend fun mutation(
        name: String,
        args: Map<String, String>,
        optimisticUpdate: OptimisticLocalStore.() -> Unit,
    ): String = run(CallKind.Mutation, name, args, optimisticUpdate).json(64)

    /// docs/spec/runtime/kotlin.yaml, Placed
    override suspend fun action(name: String, args: Map<String, String>): String =
        run(CallKind.Action, name, args).json(64)

    /// docs/spec/runtime/kotlin.yaml, Subscribed; docs/spec/queries/watches.yaml, Online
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
                    provider = device.identity.current ?: 0,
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

    /// docs/spec/runtime/kotlin.yaml, Signed
    override suspend fun setAuth(token: String?) {
        install(token?.let { held -> TokenSource { held } })
    }

    /// docs/spec/runtime/kotlin.yaml, Signed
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

    /// docs/spec/runtime/kotlin.yaml, Cleared
    override suspend fun clear() {
        try {
            hosted { device -> device.clear() }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Uploaded
    override suspend fun upload(url: String, bytes: ByteArray, contentType: String): String =
        try {
            hosted { device -> device.upload(bytes, url, contentType) }
        } catch (error: Exception) {
            throw failure(error)
        }

    /// docs/spec/runtime/kotlin.yaml, Transitioned
    internal fun transitions(): Flow<Unit> = taken.transitions

    /// docs/spec/runtime/kotlin.yaml, Subscribed, Closed
    internal val lifetime: Lifetime get() = taken.lifetime

    /// docs/spec/runtime/kotlin.yaml, Subscribed, Transitioned, Main
    internal fun failed(deposit: () -> (() -> Unit)?) = taken.turn { deposit()?.let(taken::handed) }

    /// docs/spec/sync/peers.yaml, Observed
    internal fun peers(): Flow<PeersState> = flow {
        val device = try {
            hosted { it }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
        device.report(Device.Report.Peers, true)
        try {
            emitAll(device.peers.filterNotNull())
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

    /// docs/spec/runtime/calls.yaml, Store
    override suspend fun flush() {
        try {
            hosted { device -> device.flush() }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Closed
    override suspend fun close() {
        val begun = CompletableDeferred<Unit>()
        var stopped = emptyList<Member>()
        val was = opening.withLock {
            phase.also {
                if (it !is Phase.Fenced) {
                    phase = Phase.Fenced(begun)
                    stopped = taken.lifetime.close()
                    local?.onLocalChange(LocalState.Closed)
                }
            }
        }
        for (member in stopped) member.stopped()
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

    /// docs/spec/runtime/kotlin.yaml, Marshalled, Tree, Main; docs/spec/mutations/settlement.yaml, Answered
    internal suspend fun run(
        kind: CallKind,
        name: String,
        args: Map<String, String>,
        optimisticUpdate: (OptimisticLocalStore.() -> Unit)? = null,
    ): JsonElement {
        val update = optimisticUpdate?.let { Optimism.Update(it) }
        val landed = if (kind == CallKind.Mutation) taken.make() else null
        // docs/spec/mutations/optimistic.yaml, Native
        var opened: Triple<Device, Long, CompletableDeferred<CoreAnswer>>? = null
        val (device, call, answered) = try {
            if (update != null) withContext(Dispatchers.Main.immediate) { taken.laid(optimism.apply(update)) }
            hosted { device ->
                val request = device.request(kind, name, encode(args), landed)
                val (call, answered) = device.open(update) { id -> CoreInput.Call(id, request) }
                Triple(device, call, answered).also { opened = it }
            }
        } catch (error: Throwable) {
            opened ?: run {
                if (kind == CallKind.Mutation) taken.unmake()
                if (update != null) taken.turn(laid = listOf(Optimism.Settled(update, answered = false))) {}
                throw error
            }
        }
        val answer = try {
            answered.await()
        } catch (error: CancellationException) {
            device.scope.launch { device.abandon(call) }
            throw error
        } catch (error: Exception) {
            throw failure(error)
        } finally {
            device.scope.launch { device.settled(call) }
        }
        return value(answer)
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

        override fun publish(publication: Publication, unheld: () -> Unit): (() -> (() -> Unit)?)? {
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
                when (answer) {
                    is CoreAnswer.Returned -> landed(publication.whole(answer.value), Memo(), publication)
                    is CoreAnswer.Threw -> deliver(failed(answer.failure))
                    is CoreAnswer.Failed -> deliver(failed(answer.failure))
                    null, is CoreAnswer.Done, is CoreAnswer.Fenced, is CoreAnswer.Canceled, is CoreAnswer.Committed,
                    is CoreAnswer.Left, is CoreAnswer.Provider, is CoreAnswer.Attached, is CoreAnswer.Transfer,
                    is CoreAnswer.Written -> null
                }
            } catch (error: Exception) {
                deliver(Held.Error(error.message ?: "", (failure(error) as? ClientException.ConvexException)?.data))
            }
        }

        private fun landed(node: JsonElement, memo: Memo, publication: Publication): () -> (() -> Unit)? {
            hold = Hold.Held(node, memo)
            val typed = subscriber as? TypedSubscriber
                ?: return deliver(Held.Data(publication.json(node, spelled).also { spelled = it.length }))
            return typed.prepare(node, memo)
        }

        private fun deliver(held: Held): () -> (() -> Unit)? {
            val typed = subscriber as? TypedSubscriber
            return when (held) {
                is Held.Data -> ({ ({ subscriber.onUpdate(held.json) }) })
                is Held.Error -> {
                    if (typed != null) {
                        ({ typed.depositError(held.message, held.data) })
                    } else {
                        ({ ({ subscriber.onError(held.message, held.data) }) })
                    }
                }
            }
        }
    }

    private sealed interface Held {
        data class Data(val json: String) : Held

        data class Error(val message: String, val data: String?) : Held
    }

    /// docs/spec/sync/status.yaml, Hosts
    private class Observed(private val subscriber: WebSocketStateSubscriber) {
        private val connection = subscriber as? ConnectionStateSubscriber
        private var connected = false
        private var shown: ConnectionState? = null
        private var protocolState = ProtocolState.CURRENT
        private var failure: Failure? = null
        private var paused: Paused? = null

        /// docs/spec/sync/status.yaml, Hosts
        fun report(status: Status) {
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
                if (next != shown) {
                    shown = next
                    connection.onConnectionStateChange(next)
                }
                val protocolNext = when (status.upgrade) {
                    sh.estifanos.convex.embedded.wire.Upgrade.Current -> ProtocolState.CURRENT
                    sh.estifanos.convex.embedded.wire.Upgrade.Update -> ProtocolState.UPDATE
                    sh.estifanos.convex.embedded.wire.Upgrade.Deploy -> ProtocolState.DEPLOY
                    sh.estifanos.convex.embedded.wire.Upgrade.Rebuild -> ProtocolState.REBUILD
                }
                if (protocolNext != protocolState) {
                    protocolState = protocolNext
                    connection.onProtocolChange(protocolNext)
                }
                if (status.ended != failure) {
                    failure = status.ended
                    connection.onFailureChange(
                        status.ended?.let {
                            ConvexError(it.message, embeddedData(it.code ?: "EMBEDDED_REPLICATION", it.message, it.refusal))
                        },
                    )
                }
                if (status.paused != paused) {
                    paused = status.paused
                    connection.onPausedChange(status.paused)
                }
            }
            if (status.isWebSocketConnected != connected) {
                connected = status.isWebSocketConnected
                subscriber.onStateChange(if (connected) WebSocketState.CONNECTED else WebSocketState.CONNECTING)
            }
        }
    }

    private companion object {
        /// docs/spec/runtime/kotlin.yaml, Marshalled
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

        /// docs/spec/runtime/kotlin.yaml, Tree
        fun json(bytes: ByteArray): String = values(bytes).json(bytes.size + (bytes.size shr 1))

        fun json(value: Value): String = json(Writer().also { it.value(value) }.finish())

        /// docs/spec/runtime/kotlin.yaml, Thrown
        fun coded(code: String, message: String, refusal: String? = null): ClientException.ConvexException =
            ClientException.ConvexException(embeddedData(code, message, refusal))

        /// docs/spec/runtime/kotlin.yaml, Thrown
        fun text(failure: Failure): String = failure.message

        /// docs/spec/runtime/kotlin.yaml, Thrown
        fun failed(failure: Failure): Held {
            val kept = failure.data?.let { json(it) }
            val code = failure.code
            if (code != null) return Held.Error(text(failure), embeddedData(code, failure.message, failure.refusal, kept))
            val data = failure.data ?: return Held.Error(text(failure), null)
            return Held.Error((data as? Value.Str)?.value ?: json(data), kept)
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
                    if (held.data != null) {
                        ClientException.ConvexException(held.data)
                    } else {
                        ClientException.ServerException(held.message)
                    }
                is Held.Data -> coded("EMBEDDED_INVARIANT", "a thrown call held data")
            }

        /** docs/spec/errors/codes.yaml, Bridged */
        fun internal(failure: Failure): ClientException =
            coded(failure.code ?: "EMBEDDED_INVARIANT", failure.message, failure.refusal)

        /** docs/spec/errors/codes.yaml, Bridged */
        fun failure(error: Exception): ClientException =
            when (error) {
                is ClientException -> error
                is StoreFailure -> internal(error.failure)
                is WireFailure -> internal(error.failure)
                is WireException -> coded("EMBEDDED_INVALID_ARGUMENT", error.message ?: "invalid value")
                is IllegalStateException -> internal(StoreFailure.bridge(error.message ?: "the native call failed").failure)
                else -> coded("EMBEDDED_INVARIANT", error.message ?: error.javaClass.simpleName)
            }
    }
}
