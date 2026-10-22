package dev.convex.android

/** The state of the WebSocket connection to the deployment. */
enum class WebSocketState {
    /** The replication session's socket is open. */
    CONNECTED,
    /** The socket is not open: connecting, waiting on the reconnect backoff, or offline. */
    CONNECTING,
}

/** What [MobileConvexClient] reports the replication socket's state to. */
interface WebSocketStateSubscriber {
    /** The socket's state changed; called only on a change. */
    fun onStateChange(state: WebSocketState)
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
}

/** The argument [SubscriptionHandle]'s constructor takes, kept from the official SDK's generated bindings. */
object NoPointer

/** The shape of [SubscriptionHandle]. */
interface SubscriptionHandleInterface {
    /** Ends the subscription. */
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
    class EmbeddedException(val msg: String, val code: String, val refusal: String? = null) : ClientException() {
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
    /** Runs the action [name] and answers its result's Convex JSON text. */
    suspend fun action(name: String, args: Map<String, String>): String

    /** Runs the mutation [name] and answers its result's Convex JSON text. */
    suspend fun mutation(name: String, args: Map<String, String>): String

    /** Runs the query [name] once and answers its result's Convex JSON text. */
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

    /** Closes the client's store and ends its replication; does nothing by default. */
    suspend fun close() {}
}
