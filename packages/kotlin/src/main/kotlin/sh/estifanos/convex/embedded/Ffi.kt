package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.wire.Paused

/// docs/spec/runtime/kotlin.yaml, Socket
enum class WebSocketState {
    /// docs/spec/runtime/kotlin.yaml, Socket
    CONNECTED,
    /// docs/spec/runtime/kotlin.yaml, Socket
    // ast-grep-ignore: no-ing-name-kotlin -- docs/spec/runtime/kotlin.yaml, Shape
    CONNECTING,
}

/// docs/spec/runtime/kotlin.yaml, Socket
interface WebSocketStateSubscriber {
    /// docs/spec/runtime/kotlin.yaml, Socket
    fun onStateChange(state: WebSocketState)
}

/// docs/spec/sync/status.yaml, Hosts, Facts, Inflight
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

/// docs/spec/sync/status.yaml, Protocol; docs/spec/sync/upgrade.yaml, Behind
enum class ProtocolState { CURRENT, UPDATE, DEPLOY, REBUILD }

/// docs/spec/runtime/client.yaml, Sides, Persisted; docs/spec/sync/status.yaml, Hosts
sealed class LocalState {
    data object Idle : LocalState()

    data object Unopened : LocalState()

    data class Ready(val persisted: Boolean) : LocalState()

    data class Failed(val error: ClientException) : LocalState()

    data object Closed : LocalState()
}

/// docs/spec/runtime/kotlin.yaml, Socket
internal interface ConnectionStateSubscriber : WebSocketStateSubscriber {
    fun onConnectionStateChange(state: ConnectionState)

    fun onProtocolChange(state: ProtocolState)

    fun onFailureChange(failure: ClientException.EmbeddedException?)

    fun onPausedChange(paused: Paused?)

    fun onLocalChange(state: LocalState)
}

/// docs/spec/runtime/kotlin.yaml, Signed
interface AuthTokenProvider {
    /// docs/spec/runtime/kotlin.yaml, Signed
    suspend fun fetchToken(forceRefresh: Boolean): String?
}

/// docs/spec/runtime/kotlin.yaml, Marshalled
interface QuerySubscriber {
    /// docs/spec/runtime/kotlin.yaml, Marshalled
    fun onUpdate(value: String)

    /// docs/spec/runtime/kotlin.yaml, Marshalled
    fun onError(message: String, value: String?)
}

/// docs/spec/runtime/kotlin.yaml, Subscribed
@PublishedApi
internal interface TypedSubscriber {
    fun depositEmbeddedError(error: ClientException.EmbeddedException): (() -> Unit)?

    fun depositError(message: String, value: String?): (() -> Unit)?

    /// docs/spec/runtime/kotlin.yaml, Subscribed, Applied
    fun prepare(tree: kotlinx.serialization.json.JsonElement, memo: Memo): () -> (() -> Unit)?
}

/// docs/spec/runtime/kotlin.yaml, Shape
object NoPointer

interface SubscriptionHandleInterface {
    fun cancel()
}

/// docs/spec/runtime/kotlin.yaml, Shape, Subscribed
open class SubscriptionHandle(@Suppress("UNUSED_PARAMETER") noPointer: NoPointer) :
    SubscriptionHandleInterface {
    override fun cancel() {}
}

/// docs/spec/runtime/kotlin.yaml, Thrown
sealed class ClientException : Exception() {
    /// docs/spec/runtime/kotlin.yaml, Thrown
    class InternalException(val msg: String) : ClientException() {
        override val message: String
            get() = "msg=${msg}"
    }

    /// docs/spec/runtime/kotlin.yaml, Thrown
    class ConvexException(val data: String) : ClientException() {
        override val message: String
            get() = "data=${data}"
    }

    /// docs/spec/runtime/kotlin.yaml, Thrown
    class ServerException(val msg: String) : ClientException() {
        override val message: String
            get() = "msg=${msg}"
    }

    /// docs/spec/runtime/kotlin.yaml, Thrown
    class EmbeddedException(val msg: String, val code: EmbeddedErrorCode, val refusal: String? = null) : ClientException() {
        override val message: String
            get() = "msg=${msg}"
    }
}

/// docs/spec/runtime/kotlin.yaml, Marshalled
interface MobileConvexClientInterface {
    suspend fun action(name: String, args: Map<String, String>): String

    suspend fun mutation(name: String, args: Map<String, String>): String

    /// docs/spec/runtime/kotlin.yaml, Optimistic; docs/spec/mutations/optimistic.yaml, Native
    suspend fun mutation(name: String, args: Map<String, String>, optimisticUpdate: OptimisticLocalStore.() -> Unit): String

    suspend fun query(name: String, args: Map<String, String>): String

    /// docs/spec/runtime/kotlin.yaml, Signed
    suspend fun setAuth(token: String?)

    /// docs/spec/runtime/kotlin.yaml, Signed
    suspend fun setAuthCallback(provider: AuthTokenProvider?)

    /// docs/spec/runtime/kotlin.yaml, Subscribed
    suspend fun subscribe(
        name: String,
        args: Map<String, String>,
        subscriber: QuerySubscriber,
    ): SubscriptionHandle

    /// docs/spec/runtime/calls.yaml, Store
    suspend fun flush() {}

    /// docs/spec/runtime/kotlin.yaml, Cleared
    suspend fun clear() {}

    /// docs/spec/runtime/kotlin.yaml, Closed
    suspend fun close() {}
}
