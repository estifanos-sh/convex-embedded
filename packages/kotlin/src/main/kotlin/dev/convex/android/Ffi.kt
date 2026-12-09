package dev.convex.android

/** The state of the WebSocket connection to the deployment. */
enum class WebSocketState {
    /** The replication session's socket is open. */
    CONNECTED,
    /** The socket is not open: connecting, waiting on the reconnect backoff, or offline. */
    // convex-mobile's own `WebSocketState`, spelled as the SDK spells it.
    // ast-grep-ignore: no-ing-name-kotlin
    CONNECTING,
}

/** What [MobileConvexClient] reports the replication socket's state to. */
interface WebSocketStateSubscriber {
    /** The socket's state changed; called only on a change. */
    fun onStateChange(state: WebSocketState)
}

/**
 * Convex's `ConnectionState`: the replication session's socket, and the requests in flight on it.
 *
 * Every write the device committed and the deployment has not yet settled is a mutation in flight
 * from its commit, online or offline. [timeOfOldestInflightRequest] is the wall time the oldest of
 * them was requested at, as a report only (`docs/spec/sync/status.yaml, Hosts`).
 *
 * @property hasInflightRequests a mutation or action is in flight
 * @property isWebSocketConnected the replication session's socket is open
 * @property timeOfOldestInflightRequest when the oldest mutation or action in flight was requested, or null with none in flight
 * @property hasEverConnected the socket has opened at least once
 * @property connectionCount how many times the socket has opened
 * @property connectionRetries how many attempts in a row have failed to open the socket
 * @property inflightMutations the mutations in flight, the device's unsettled writes among them
 * @property inflightActions the actions in flight
 */
data class ConnectionState(
    val hasInflightRequests: Boolean,
    val isWebSocketConnected: Boolean,
    val timeOfOldestInflightRequest: java.time.Instant?,
    val hasEverConnected: Boolean,
    val connectionCount: Long,
    val connectionRetries: Long,
    val inflightMutations: Long,
    val inflightActions: Long,
)

/** Whether the deployment speaks this build's wire contract (`docs/spec/sync/status.yaml, Protocol`). */
enum class ProtocolState { CURRENT, MISMATCHED }

/** A [WebSocketStateSubscriber] that also hears each change of the client's [ConnectionState]. */
internal interface ConnectionStateSubscriber : WebSocketStateSubscriber {
    fun onConnectionStateChange(state: ConnectionState)

    fun onProtocolChange(state: ProtocolState)

    fun onFailureChange(failure: ClientException.EmbeddedException?)
}

/** A source of ID tokens, asked whenever the client needs one (and again with `forceRefresh`). */
interface AuthTokenProvider {
    /** The current ID token, or null for none; a fresh one when [forceRefresh] is true. */
    suspend fun fetchToken(forceRefresh: Boolean): String?
}

/** What [MobileConvexClientInterface.subscribe] delivers a query's results to. */
interface QuerySubscriber {
    /** The query's result, as Convex JSON text. */
    fun onUpdate(value: String)

    /** The query failed: [value] is the JSON text of a `ConvexError`'s data, null for any other error. */
    fun onError(message: String, value: String?)
}

/** A [QuerySubscriber] [ConvexClient] makes, handed a failure that carries an Embedded code whole. */
@PublishedApi
internal interface TypedSubscriber {
    fun onEmbeddedError(error: ClientException.EmbeddedException)

    /** Decodes [tree] now, off the main thread, reusing what [memo] kept, and returns what sends it. */
    fun decoded(tree: kotlinx.serialization.json.JsonElement, memo: Memo): () -> Unit
}

/** The argument [SubscriptionHandle]'s constructor takes, kept from the official SDK's generated bindings. */
object NoPointer

interface SubscriptionHandleInterface {
    fun cancel()
}

/** A subscription's handle: [cancel] ends it, after which its subscriber hears nothing more. */
open class SubscriptionHandle(@Suppress("UNUSED_PARAMETER") noPointer: NoPointer) :
    SubscriptionHandleInterface {
    override fun cancel() {}
}

/**
 * What a [MobileConvexClientInterface] call throws; [ConvexClient] converts it with [toError]
 * before it reaches the caller.
 */
sealed class ClientException : Exception() {
    /** A failure of the client itself. */
    class InternalException(val msg: String) : ClientException() {
        override val message: String
            get() = "msg=${msg}"
    }

    /** A `ConvexError` a handler threw; [data] is the JSON text of its data. */
    class ConvexException(val data: String) : ClientException() {
        override val message: String
            get() = "data=${data}"
    }

    /** Any other error a handler threw, with its message. */
    class ServerException(val msg: String) : ClientException() {
        override val message: String
            get() = "msg=${msg}"
    }

    /** A failure that carries one of Convex Embedded's error codes, and the refusal it names when it names one. */
    class EmbeddedException(val msg: String, val code: EmbeddedErrorCode, val refusal: String? = null) : ClientException() {
        override val message: String
            get() = "msg=${msg}"
    }
}

/**
 * The client ConvexClient marshals its calls to: JSON text in, JSON text out. A deployment's
 * client and this library's both speak it.
 *
 * Each `args` value is the Convex JSON text of one argument; a failure is a [ClientException].
 */
interface MobileConvexClientInterface {
    suspend fun action(name: String, args: Map<String, String>): String

    suspend fun mutation(name: String, args: Map<String, String>): String

    suspend fun query(name: String, args: Map<String, String>): String

    /** Authenticates later calls with [token], or as no one when it is null. */
    suspend fun setAuth(token: String?)

    /** Authenticates later calls with the tokens [provider] fetches, or as no one when it is null. */
    suspend fun setAuthCallback(provider: AuthTokenProvider?)

    /** Delivers the query [name]'s results to [subscriber] until the handle is cancelled. */
    suspend fun subscribe(
        name: String,
        args: Map<String, String>,
        subscriber: QuerySubscriber,
    ): SubscriptionHandle

    /** Returns once every write committed before it is durable on the device; does nothing by default. */
    suspend fun flush() {}

    /** Drops the signed-in user's stored rows; writes not yet sent stay and sync. Does nothing by default. */
    suspend fun clear() {}

    /** Closes the client's store and ends its replication; does nothing by default. */
    suspend fun close() {}
}
