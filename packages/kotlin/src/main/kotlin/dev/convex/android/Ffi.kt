package dev.convex.android

/** The state of the WebSocket connection to the deployment. */
enum class WebSocketState {
    CONNECTED,
    CONNECTING,
}

interface WebSocketStateSubscriber {
    fun onStateChange(state: WebSocketState)
}

/** A source of ID tokens, asked whenever the client needs one (and again with `forceRefresh`). */
interface AuthTokenProvider {
    suspend fun fetchToken(forceRefresh: Boolean): String?
}

interface QuerySubscriber {
    fun onUpdate(value: String)

    fun onError(message: String, value: String?)
}

object NoPointer

interface SubscriptionHandleInterface {
    fun cancel()
}

open class SubscriptionHandle(@Suppress("UNUSED_PARAMETER") noPointer: NoPointer) :
    SubscriptionHandleInterface {
    override fun cancel() {}
}

sealed class ClientException : Exception() {
    class InternalException(val msg: String) : ClientException() {
        override val message: String
            get() = "msg=${msg}"
    }

    class ConvexException(val data: String) : ClientException() {
        override val message: String
            get() = "data=${data}"
    }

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
 */
interface MobileConvexClientInterface {
    suspend fun action(name: String, args: Map<String, String>): String

    suspend fun mutation(name: String, args: Map<String, String>): String

    suspend fun query(name: String, args: Map<String, String>): String

    suspend fun setAuth(token: String?)

    suspend fun setAuthCallback(provider: AuthTokenProvider?)

    suspend fun subscribe(
        name: String,
        args: Map<String, String>,
        subscriber: QuerySubscriber,
    ): SubscriptionHandle

    suspend fun flush() {}

    suspend fun close() {}
}
