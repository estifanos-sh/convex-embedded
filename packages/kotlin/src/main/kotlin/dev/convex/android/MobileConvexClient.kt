package dev.convex.android

import dev.convex.embedded.Described
import dev.convex.embedded.Deployment
import dev.convex.embedded.Device
import dev.convex.embedded.StoreFailure
import dev.convex.embedded.TokenSource
import dev.convex.embedded.Watching
import dev.convex.embedded.wire.CallKind
import dev.convex.embedded.wire.ConvexJson
import dev.convex.embedded.wire.CoreAnswer
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.Failure
import dev.convex.embedded.wire.Reader
import dev.convex.embedded.wire.Value
import dev.convex.embedded.wire.WireException
import dev.convex.embedded.wire.WireFailure
import dev.convex.embedded.wire.Writer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive

/**
 * The client [ConvexClient] marshals to, over this device's store: queries, mutations and actions
 * run in the core on the device against its durable store, and replicate with the deployment named
 * by [deploymentUrl]. An empty [deploymentUrl] is a device with no deployment, which runs only its
 * device-only functions.
 *
 * The store opens on the first call, as the deployment's client connects on its first.
 */
class MobileConvexClient(
    private val deploymentUrl: String,
    private val clientId: String,
    private val webSocketStateSubscriber: WebSocketStateSubscriber?,
    private val store: EmbeddedStore = EmbeddedStore.default(),
) : MobileConvexClientInterface {
    private val opening = Mutex()
    private var device: Device? = null
    private var monitor: NetworkMonitor? = null

    private suspend fun opened(): Device = opening.withLock {
        device ?: open().also { device = it }
    }

    private suspend fun open(): Device {
        val deployment = deploymentUrl.takeIf { it.isNotEmpty() }?.let { Deployment(it, clientId) }
        val opened = try {
            Device.open(store.path, store.application, deployment)
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
        webSocketStateSubscriber?.let { subscriber ->
            var connected = false
            opened.onStatus = { status ->
                if (status.isWebSocketConnected != connected) {
                    connected = status.isWebSocketConnected
                    subscriber.onStateChange(if (connected) WebSocketState.CONNECTED else WebSocketState.CONNECTING)
                }
            }
        }
        if (deployment != null) {
            monitor = NetworkMonitor(EmbeddedContext.application) { online ->
                opened.scope.launch { opened.give(CoreInput.Network(online)) }
            }.also { it.start() }
        }
        return opened
    }

    override suspend fun query(name: String, args: Map<String, String>): String =
        run(CallKind.Query, name, args)

    override suspend fun mutation(name: String, args: Map<String, String>): String =
        run(CallKind.Mutation, name, args)

    override suspend fun action(name: String, args: Map<String, String>): String =
        run(CallKind.Action, name, args)

    override suspend fun subscribe(
        name: String,
        args: Map<String, String>,
        subscriber: QuerySubscriber,
    ): SubscriptionHandle {
        val device = opened()
        val request = try {
            encode(args)
        } catch (error: Exception) {
            throw failure(error)
        }
        return withContext(device.host) {
            requireCallable(device, name, CallKind.Query)
            val watcher = Watcher(subscriber)
            watcher.id = device.watching(watcher)
            device.give(
                CoreInput.Watch(
                    watch = watcher.id,
                    provider = device.identity.current,
                    request = device.request(CallKind.Query, name, request),
                    hosted = device.deployment != null,
                ),
            )
            object : SubscriptionHandle(NoPointer) {
                override fun cancel() {
                    device.scope.launch { device.unwatch(watcher.id) }
                }
            }
        }
    }

    override suspend fun setAuth(token: String?) {
        install(token?.let { held -> TokenSource { held } })
    }

    override suspend fun setAuthCallback(provider: AuthTokenProvider?) {
        install(provider?.let { held -> TokenSource { refresh -> held.fetchToken(refresh) } })
    }

    private suspend fun install(source: TokenSource?) {
        val device = opened()
        withContext(device.host) { device.identity.install(source) }
    }

    override suspend fun flush() {
        val device = opened()
        try {
            withContext(device.host) { device.flush() }
        } catch (error: StoreFailure) {
            throw internal(error.failure)
        }
    }

    override suspend fun close() {
        val device = opening.withLock { device.also { device = null } } ?: return
        monitor?.stop()
        monitor = null
        device.close()
    }

    private suspend fun run(kind: CallKind, name: String, args: Map<String, String>): String {
        val device = opened()
        val request = try {
            encode(args)
        } catch (error: Exception) {
            throw failure(error)
        }
        return withContext(device.host) {
            requireCallable(device, name, kind)
            val replicated = kind == CallKind.Mutation && device.described(name)?.local == false
            val (call, answered) = device.open { id ->
                CoreInput.Call(
                    id,
                    device.request(kind, name, request, if (replicated) device.mutationId() else null),
                )
            }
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
    }

    /** A call names a function the pack registers, of the kind it is made as, which is public. */
    private fun requireCallable(device: Device, name: String, kind: CallKind) {
        val described = device.described(name)
            ?: throw coded("EMBEDDED_INVALID_ARGUMENT", "not a registered function: $name")
        val expected = kind.name.lowercase()
        if (described.kind != expected) {
            throw coded("EMBEDDED_INVALID_ARGUMENT", "$name is not a $expected")
        }
        if (described.internal) {
            throw coded("EMBEDDED_INVALID_ARGUMENT", "$name is internal and cannot be called from the public client.")
        }
        if (kind == CallKind.Action && !described.local) {
            throw coded("EMBEDDED_UNSUPPORTED", "$name is an action of the deployment, which this client does not yet run.")
        }
    }

    private class Watcher(private val subscriber: QuerySubscriber) : Watching {
        var id = 0L

        override fun publish(answer: CoreAnswer?) {
            when (answer) {
                is CoreAnswer.Returned -> subscriber.onUpdate(json(answer.value))
                is CoreAnswer.Threw -> deliver(failed(answer.failure))
                is CoreAnswer.Failed -> subscriber.onError(text(answer.failure), null)
                else -> {}
            }
        }

        private fun deliver(held: Held) {
            when (held) {
                is Held.Data -> subscriber.onUpdate(held.json)
                is Held.Error -> subscriber.onError(held.message, held.data)
            }
        }
    }

    private sealed interface Held {
        data class Data(val json: String) : Held

        data class Error(val message: String, val data: String?, val code: String? = null, val refusal: String? = null) : Held
    }

    private companion object {
        val parser = Json

        fun encode(args: Map<String, String>): ByteArray {
            val fields = LinkedHashMap<String, Value>(args.size)
            for ((name, text) in args) fields[name] = ConvexJson.value(parser.parseToJsonElement(text))
            return Writer().also { it.value(Value.Obj(fields)) }.finish()
        }

        fun json(bytes: ByteArray): String {
            val input = Reader(bytes)
            val value = input.value()
            input.finish()
            return ConvexJson.json(value).toString()
        }

        /** The exception for `message` under `code`: the typed one a coded failure is, plain for none. */
        fun coded(code: String, message: String, refusal: String? = null): ClientException =
            ClientException.EmbeddedException(message, code, refusal)

        /** A failure as the message the official SDK's exceptions carry: its words alone, as the deployment's own error message reads. */
        fun text(failure: Failure): String = failure.message

        /** What a handler threw: a `ConvexError`'s data, or a typed error's message. */
        fun failed(failure: Failure): Held {
            val data = failure.data ?: return Held.Error(text(failure), null, failure.code, failure.refusal)
            val json = ConvexJson.json(data)
            return Held.Error((json as? JsonPrimitive)?.takeIf { it.isString }?.content ?: json.toString(), json.toString())
        }

        fun value(answer: CoreAnswer): String =
            when (answer) {
                is CoreAnswer.Returned -> json(answer.value)
                is CoreAnswer.Threw -> throw exception(failed(answer.failure))
                is CoreAnswer.Rejected ->
                    throw answer.data?.let { ClientException.ConvexException(ConvexJson.json(it).toString()) }
                        ?: coded("EMBEDDED_REJECTED", answer.error ?: "the mutation ${answer.mutationId} was rejected")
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
                else -> ClientException.InternalException(error.message ?: error.javaClass.simpleName)
            }
    }
}
