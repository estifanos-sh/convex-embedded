package dev.convex.android

import android.content.Context
import android.util.Log
import dev.convex.embedded.wire.CallKind
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.Contextual
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.modules.SerializersModule
import kotlinx.serialization.modules.contextual
import kotlinx.serialization.serializer

/** The version this package reports in its `Convex-Client` header. */
private const val LIBRARY_VERSION = "0.0.0"

@PublishedApi
internal val jsonApi = Json {
    ignoreUnknownKeys = true
    allowSpecialFloatingPointValues = true
    // This allows Int, Long, Float or Double values anywhere to be annotated with @ConvexNum which
    // knows the special JSON format that Convex uses for those values.
    serializersModule =
        SerializersModule {
            contextual(Int64ToIntDecoder)
            contextual(Int64ToLongDecoder)
            contextual(Float64ToFloatDecoder)
            contextual(Float64ToDoubleDecoder)
        }
}

/** A [Long] read from a Convex `Int64` (`{"$integer": ...}`). */
typealias Int64 = @Serializable(Int64ToLongDecoder::class) Long
/** A [Double] read from a Convex `Float64`, NaN and the infinities included. */
typealias Float64 = @Serializable(Float64ToDoubleDecoder::class) Double
/** An [Int] read from a Convex `Int64`, truncated to 32 bits. */
typealias Int32 = @Serializable(Int64ToIntDecoder::class) Int
/** A [Float] read from a Convex `Float64`. */
typealias Float32 = @Serializable(Float64ToFloatDecoder::class) Float
/** Marks an [Int], [Long], [Float] or [Double] property to be read from Convex's JSON encoding of numbers. */
typealias ConvexNum = Contextual

/**
 * A client API for interacting with a Convex backend.
 *
 * Convex's Android `ConvexClient` calls, over this device's store, plus `flush()`, `close()`,
 * [connectionStateFlow], [ServerError.code] and [ServerError.refusal] for a coded failure, [ClientException.EmbeddedException],
 * and [EmbeddedStore] (named through [ffiClientFactory] and [MobileConvexClient]'s `store`
 * parameter).
 *
 * A replicated query or mutation and a device-only function run on the device, online or offline,
 * and every other function runs on the deployment over the one replication socket. The store
 * opens, and replication starts, on the first call. The client opens the default [EmbeddedStore]
 * of the application's context; another store goes through [ffiClientFactory].
 *
 * Consumers of this client should use Kotlin's JSON serialization to handle data sent to/from the
 * Convex backend.
 *
 * ```kotlin
 * val client = ConvexClient("https://<deployment>.convex.cloud")
 *
 * client.subscribe<Page>("documents:list", mapOf("paginationOpts" to opts)).collect { result -> }
 * client.mutation("meta:updateLikes", mapOf("id" to id, "delta" to 1.0))
 * ```
 *
 * @param deploymentUrl the deployment's URL; an empty one is a device with no deployment, where
 *   only device-only functions run and every other call fails `EMBEDDED_OFFLINE`
 * @param ffiClientFactory makes the client calls are marshalled to; pass
 *   `{ url, id, sub -> MobileConvexClient(url, id, sub, EmbeddedStore.open(context, "other.store")) }`
 *   for another store
 */
open class ConvexClient(
    deploymentUrl: String,
    exporter: SpanExporter? = null,
    ffiClientFactory: (deploymentUrl: String, clientId: String, webSocketStateSubscriber: WebSocketStateSubscriber?) -> MobileConvexClientInterface =
        { url, id, subscriber -> MobileConvexClient(url, id, subscriber, exporter = exporter) }
) {
    private val _webSocketStateFlow = MutableStateFlow(WebSocketState.CONNECTING)
    private val _connectionStateFlow = MutableStateFlow(
        ConnectionState(
            hasInflightRequests = false,
            isWebSocketConnected = false,
            timeOfOldestInflightRequest = null,
            hasEverConnected = false,
            connectionCount = 0,
            connectionRetries = 0,
            inflightMutations = 0,
            inflightActions = 0,
        )
    )
    private val _protocolFlow = MutableStateFlow(ProtocolState.CURRENT)
    private val _failureFlow = MutableStateFlow<ClientException.EmbeddedException?>(null)
    private val webSocketStateSubscriber = object : ConnectionStateSubscriber {
        override fun onStateChange(state: WebSocketState) {
            _webSocketStateFlow.value = state
            val connected = state == WebSocketState.CONNECTED
            _connectionStateFlow.update { held ->
                if (held.isWebSocketConnected == connected) held
                else held.copy(
                    isWebSocketConnected = connected,
                    hasEverConnected = held.hasEverConnected || connected,
                    connectionCount = held.connectionCount + if (connected) 1 else 0,
                )
            }
        }

        override fun onConnectionStateChange(state: ConnectionState) {
            _connectionStateFlow.value = state
        }

        override fun onProtocolChange(state: ProtocolState) {
            _protocolFlow.value = state
        }

        override fun onFailureChange(failure: ClientException.EmbeddedException?) {
            _failureFlow.value = failure
        }
    }

    @PublishedApi
    internal val ffiClient =
        ffiClientFactory(
            deploymentUrl,
            "kotlin-$LIBRARY_VERSION",
            webSocketStateSubscriber
        )

    /**
     * The result of the call [name] as the tree the application's decoder reads: the device's own
     * answer read straight from its value encoding, or the JSON a client [ffiClientFactory] made
     * answers.
     */
    @PublishedApi
    internal suspend fun result(kind: CallKind, name: String, args: Map<String, Any?>?): JsonElement {
        val encoded = args?.mapValues { it.value.toJsonElement().toString() } ?: mapOf()
        val client = ffiClient
        if (client is MobileConvexClient) return client.run(kind, name, encoded)
        return jsonApi.parseToJsonElement(if (kind == CallKind.Mutation) client.mutation(name, encoded) else client.action(name, encoded))
    }

    /**
     * A [Flow] of [WebSocketState].
     *
     * Will change states as the underlying state of the WebSocket connection to Convex changes.
     *
     * Starts at [WebSocketState.CONNECTING] and moves only once the store opens on the first call;
     * a client with no deployment never connects.
     */
    val webSocketStateFlow: StateFlow<WebSocketState> = _webSocketStateFlow.asStateFlow()

    /**
     * A [StateFlow] of Convex's [ConnectionState] of this client: convex-js's `connectionState()` and
     * `subscribeToConnectionState()`, not in the official SDK.
     *
     * The socket facts follow every client's [WebSocketStateSubscriber.onStateChange]; the in-flight
     * facts and the oldest request's time come from the store's own [MobileConvexClient] alone.
     *
     * Every write the device committed and the deployment has not yet settled counts in
     * [ConnectionState.inflightMutations] from its commit, so a client is synced only while its
     * socket is open and nothing is in flight. Holds nothing connected and nothing in flight until
     * the store opens on the first call.
     */
    val connectionStateFlow: StateFlow<ConnectionState> = _connectionStateFlow.asStateFlow()

    /** A [StateFlow] of whether the deployment speaks this build's wire contract, so an application can ask its user to update. */
    val protocolFlow: StateFlow<ProtocolState> = _protocolFlow.asStateFlow()

    /**
     * A [StateFlow] of the failure replication ended by, null while none holds: its
     * [ClientException.EmbeddedException.code] is [EmbeddedErrorCode.INVARIANT] for a fault of the
     * driver's own and [EmbeddedErrorCode.REPLICATION] for an answer of the deployment's the device
     * cannot take. It holds until the network comes back up or replication starts again, never on a
     * clock (`docs/spec/sync/status.yaml, Failed`); [connectionStateFlow] keeps Convex's shape, and
     * queries still answer from the store meanwhile.
     */
    val failureFlow: StateFlow<ClientException.EmbeddedException?> = _failureFlow.asStateFlow()

    /**
     * A [Flow] of the rooms this device is seated in and how far each member's edits have reached
     * it, each time the report moves: convex-js's `client.peers()` and `subscribeToPeers()`, not in
     * the official SDK. The device reports its rooms only while the flow is collected, so nothing
     * is emitted before the first report, and a client whose calls reach no store of this device
     * emits nothing.
     */
    val peersFlow: Flow<List<PeerRoom>> = flow {
        val client = ffiClient
        if (client is MobileConvexClient) emitAll(client.peers())
    }

    /** docs/spec/sync/peers.yaml, Observed */
    val keysFlow: Flow<dev.convex.embedded.wire.KeysReport> = flow {
        val client = ffiClient
        if (client is MobileConvexClient) emitAll(client.keys())
    }

    /**
     * Subscribes to the query with the given [name] and converts data from the subscription into a
     * [Flow] of [Result]s containing [T].
     *
     * If there is an error generating [T], the [Result] will contain either a [ConvexError] (for
     * application specific errors) or a [ServerError]. A value that cannot be decoded as [T] is not
     * a [Result]: it cancels the [Flow] with that exception as its cause, as Convex's client does.
     *
     * The upstream Convex subscription will be canceled if whatever is subscribed to the [Flow]
     * stops listening.
     *
     * Online, the first result is the deployment's copy of what the query reads, and nothing is
     * emitted until it lands on the device; offline, results come from the device's store. A coded
     * failure arrives as a [ServerError] carrying its [ServerError.code] and [ServerError.refusal].
     *
     * Results are sent from the main thread, every subscription's result of one change in one
     * message, as Convex's client lands one transition in every query: work the main thread runs
     * after a result (a post from its collector) sees every subscription's result of it.
     *
     * @param T result data type that will be decoded from JSON
     */
    inline fun <reified T> subscribe(
        name: String, args: Map<String, Any?>? = null
    ): Flow<Result<T>> = subscription(ffiClient, name, args, jsonApi.serializersModule.serializer<T>())

    /**
     * Executes the action with the given [name] and [args] and returns the result.
     *
     * The [args] should be a map of [String] to any data that can be serialized to JSON.
     *
     * For actions that don't return a value, prefer calling the version of this method that doesn't
     * require a return type parameter.
     *
     * A device-only action runs on the device, online or offline. A Convex action runs on the
     * deployment once and is never queued: it fails a [ServerError] with [ServerError.code]
     * `EMBEDDED_OFFLINE` when the deployment cannot be reached.
     *
     * @param T data type that will be decoded from JSON and returned
     * @throws ConvexError for a `ConvexError` the handler threw
     * @throws ServerError for any other error, with [ServerError.code] and [ServerError.refusal]
     *   for a coded one
     * @throws InternalError when the result cannot be decoded as [T]
     */
    suspend inline fun <reified T> action(name: String, args: Map<String, Any?>? = null): T {
        try {
            val result = result(CallKind.Action, name, args)
            try {
                return jsonApi.decodeFromJsonElement<T>(result)
            } catch (e: Throwable) {
                throw InternalError(
                    "Failed to decode JSON, ensure you're using types compatible with Convex in your return value",
                    e
                )
            }
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /**
     * Executes the action with the given [name] and [args] and returns the result.
     *
     * The [args] should be a map of [String] to any data that can be serialized to JSON.
     *
     * This version requires that the remote action returns null or no value. If you wish to
     * return a value from an action, use the version of the method that allows specifying the
     * return type.
     */
    @JvmName("voidAction")
    suspend fun action(name: String, args: Map<String, Any?>? = null) {
        action<Unit?>(name = name, args = args)
    }

    /**
     * Executes the mutation with the given [name] and [args] and returns the result.
     *
     * The [args] should be a map of [String] to any data that can be serialized to JSON.
     *
     * For actions that don't return a value, prefer calling the version of this method that doesn't
     * require a return type parameter.
     *
     * A replicated or device-only mutation returns once its rows are committed to the store's file,
     * online or offline (it survives a power cut once a later [flush] or [close] returns); the
     * deployment runs a replicated one again when it syncs. A plain Convex mutation waits in memory
     * for the deployment's answer and is not kept across a restart.
     *
     * @param T data type that will be decoded from JSON and returned
     * @throws ConvexError for a `ConvexError` the handler threw
     * @throws ServerError for any other error, with [ServerError.code] and [ServerError.refusal]
     *   for a coded one (such as `EMBEDDED_INADMISSIBLE` with refusal `limitExceeded`,
     *   `EMBEDDED_UNHELD`, `EMBEDDED_OFFLINE` or `EMBEDDED_CLOSED`)
     * @throws InternalError when the result cannot be decoded as [T]
     */
    suspend inline fun <reified T> mutation(name: String, args: Map<String, Any?>? = null): T {
        try {
            val result = result(CallKind.Mutation, name, args)
            try {
                return jsonApi.decodeFromJsonElement<T>(result)
            } catch (e: Throwable) {
                throw InternalError(
                    "Failed to decode JSON, ensure you're using types compatible with Convex in your return value",
                    e
                )
            }
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /**
     * Executes the mutation with the given [name] and [args].
     *
     * The [args] should be a map of [String] to any data that can be serialized to JSON.
     *
     * This version requires that the remote mutation returns null or no value. If you wish to
     * return a value from a mutation, use the version of the method that allows specifying the
     * return type.
     */
    @JvmName("voidMutation")
    suspend fun mutation(name: String, args: Map<String, Any?>? = null) {
        mutation<Unit?>(name = name, args = args)
    }

    /**
     * Returns once every write committed before the call is durable on the device, surviving a
     * power cut.
     *
     * Not in Convex's client. Opens the store if no call has yet; a failure is thrown as a
     * [ServerError] carrying its code, as a call's is.
     */
    suspend fun flush() {
        try {
            ffiClient.flush()
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /**
     * Drops the signed-in user's stored rows, as a sign-out flow does before [logout]: call it once
     * [connectionStateFlow] shows no mutation in flight to leave nothing of the user on the device.
     * Writes not yet sent stay in the outbox and sync when the deployment is reachable; nothing is
     * lost. Other users' rows are untouched, and subscriptions reread the emptied partition. The
     * TypeScript client's `reset()`, which erases the whole store and its outbox, has no counterpart
     * here.
     *
     * Not in Convex's client. Opens the store if no call has yet; a failure is thrown as a
     * [ServerError] carrying its code, as a call's is.
     */
    suspend fun clear() {
        try {
            ffiClient.clear()
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /**
     * Closes the device's store once every write is durable, and ends its replication.
     *
     * Not in Convex's client. The store settles every call in flight as it closes (a hosted call a
     * socket already took fails with [ServerError.code] `EMBEDDED_HOSTED_INDETERMINATE`), and every
     * subscription stops emitting, without completing. A call made after `close` fails with
     * [ServerError.code] `EMBEDDED_CLOSED`.
     */
    suspend fun close() {
        try {
            ffiClient.close()
        } catch (e: ClientException) {
            throw e.toError()
        }
    }
}

/**
 * Like [ConvexClient], but supports integration with an authentication provider via [AuthProvider].
 *
 * @param T the data returned from the [AuthProvider] upon successful authentication
 */
class ConvexClientWithAuth<T>(
    deploymentUrl: String,
    private val authProvider: AuthProvider<T>,
    private val coroutineScope: CoroutineScope = CoroutineScope(SupervisorJob()),
    exporter: SpanExporter? = null,
    ffiClientFactory: (deploymentUrl: String, clientId: String, webSocketSocketStateSubscriber: WebSocketStateSubscriber?) -> MobileConvexClientInterface =
        { url, id, subscriber -> MobileConvexClient(url, id, subscriber, exporter = exporter) }
) : ConvexClient(deploymentUrl, exporter, ffiClientFactory) {
    private val _authState = MutableStateFlow<AuthState<T>>(AuthState.Unauthenticated())
    /** Owns [auth] and every change of [_authState], so the two move together. */
    private val owner = Mutex()
    private var auth: Auth<T> = Auth.SignedOut()

    /**
     * Where authentication stands, the bridge the client's calls read tokens from inside it: a
     * login [Auth.Asked] waits on its provider and ends only if the state is still that same
     * login, so a logout or a later login in between supersedes it; it remembers the settled
     * state it left, restored if installing its bridge fails.
     */
    private sealed interface Auth<T> {
        class SignedOut<T> : Auth<T>

        class Asked<T>(val previous: Auth<T>, val shown: AuthState<T>) : Auth<T>

        class SignedIn<T>(val bridge: AuthTokenProviderBridge, val data: T) : Auth<T>
    }

    /**
     * A [Flow] of [AuthState] that represents the authentication state of this client instance.
     *
     * The device keeps each user's rows and writes apart: a call runs as the identity set before it.
     */
    val authState: StateFlow<AuthState<T>> = _authState

    /**
     * Triggers a UI driven login flow and updates the [authState].
     *
     * The [authState] is set to [AuthState.AuthLoading] immediately upon calling this method and
     * will change to either [AuthState.Authenticated] or [AuthState.Unauthenticated] depending on
     * the result.
     */
    suspend fun login(context: Context): Result<T> =
        loginWithStrategy { cb -> authProvider.login(context, cb) }

    /**
     * Triggers a cached, UI-less re-authentication flow using previously stored credentials and
     * updates the [authState].
     *
     * If no credentials were previously stored, or if there is an error reusing stored credentials,
     * the resulting [authState] will be [AuthState.Unauthenticated]. If supported by the
     * [AuthProvider], a call to [login] should store another set of credentials upon successful
     * authentication.
     *
     * The [authState] is set to [AuthState.AuthLoading] immediately upon calling this method and
     * will change to either [AuthState.Authenticated] or [AuthState.Unauthenticated] depending on
     * the result.
     *
     * @throws NotImplementedError if the [AuthProvider] doesn't support [loginFromCache]
     */
    suspend fun loginFromCache(): Result<T> =
        loginWithStrategy { cb -> authProvider.loginFromCache(cb) }

    /**
     * Triggers a logout flow and updates the [authState].
     *
     * The [authState] will change to [AuthState.Unauthenticated] if logout is successful.
     */
    suspend fun logout(context: Context): Result<Void?> {
        val result = authProvider.logout(context)
        if (result.isSuccess) {
            owner.withLock {
                ffiClient.setAuthCallback(null)
                auth = Auth.SignedOut()
                _authState.value = AuthState.Unauthenticated()
            }
        }
        return result
    }

    private suspend fun loginWithStrategy(
        strategy: suspend (onIdToken: (String?) -> Unit) -> Result<T>
    ): Result<T> {
        val asked = owner.withLock {
            val now = auth
            Auth.Asked(if (now is Auth.Asked) now.previous else now, if (now is Auth.Asked) now.shown else _authState.value)
                .also {
                    auth = it
                    _authState.value = AuthState.AuthLoading()
                }
        }
        val idTokenHandler = onIdTokenHandler()
        val result = strategy(idTokenHandler)
        owner.withLock {
            if (auth !== asked) return result.fold({ Result.failure(CancellationException("a later login or logout superseded this login")) }, { result })
            result.onSuccess { authData ->
                val token = authProvider.extractIdToken(authData)
                val bridge = AuthTokenProviderBridge(
                    token = token,
                    getValidToken = {
                        authProvider.loginFromCache(idTokenHandler).getOrNull()
                            ?.let { authProvider.extractIdToken(it) }
                    }
                )
                try {
                    ffiClient.setAuthCallback(bridge)
                } catch (error: Exception) {
                    auth = asked.previous
                    _authState.value = asked.shown
                    throw error
                }
                auth = Auth.SignedIn(bridge, authData)
                _authState.value = AuthState.Authenticated(authData)
            }.onFailure {
                if (asked.previous is Auth.SignedIn) {
                    try {
                        ffiClient.setAuthCallback(null)
                    } catch (error: Exception) {
                        Log.e("ConvexClientWithAuth", "Error clearing the previous login", error)
                    }
                }
                auth = Auth.SignedOut()
                _authState.value = AuthState.Unauthenticated()
            }
        }
        return result
    }

    /**
     * Creates a handler for token updates from the auth provider.
     *
     * This handler is passed to the auth provider during login and should be called
     * whenever a fresh token is available or when the session becomes invalid.
     */
    private fun onIdTokenHandler(): (String?) -> Unit = { token ->
        coroutineScope.launch {
            owner.withLock {
                try {
                    if (token != null) {
                        val current = auth as? Auth.SignedIn ?: return@withLock
                        val next = AuthTokenProviderBridge(token, current.bridge.getValidToken)
                        ffiClient.setAuthCallback(next)
                        auth = Auth.SignedIn(next, current.data)
                    } else {
                        ffiClient.setAuthCallback(null)
                        auth = Auth.SignedOut()
                        _authState.value = AuthState.Unauthenticated()
                    }
                } catch (e: Exception) {
                    Log.e("ConvexClientWithAuth", "Error handling token refresh", e)
                    auth = Auth.SignedOut()
                    _authState.value = AuthState.Unauthenticated()
                }
            }
        }
    }

    /**
     * Adapts the push-based [onIdToken] model to the pull-based [AuthTokenProvider] callback
     * model: the token last pushed, or a fresh one from [getValidToken] when the core forces a
     * refresh. The core holds the token it last read and decides when to read another, so the
     * bridge keeps none; a pushed token installs a new bridge.
     */
    private class AuthTokenProviderBridge(
        private val token: String?,
        val getValidToken: suspend () -> String?
    ) : AuthTokenProvider {
        override suspend fun fetchToken(forceRefresh: Boolean): String? =
            if (forceRefresh) getValidToken() else token
    }
}

/**
 * Authentication states that can be experienced when using an [AuthProvider] with
 * [ConvexClientWithAuth].
 */
sealed class AuthState<T> {
    /**
     * The state that represents an authenticated user.
     *
     * Provides [userInfo] for consumers.
     */
    data class Authenticated<T>(val userInfo: T) : AuthState<T>()

    /**
     * The state that represents an unauthenticated user.
     */
    class Unauthenticated<T> : AuthState<T>()

    /**
     * The state that represents an ongoing authentication attempt.
     */
    class AuthLoading<T> : AuthState<T>()
}

/**
 * An authentication provider, used with [ConvexClientWithAuth].
 *
 * @param T the type of data included upon a successful authentication attempt
 */
interface AuthProvider<T> {
    /**
     * Trigger a login flow, which might launch a new UI/screen.
     *
     * @param context typically an Activity which can be used to launch login UI
     * @param onIdToken a callback to invoke with a fresh JWT ID token. The auth provider should
     *   store this callback and invoke it whenever a new token is available (e.g., on token refresh).
     *   Call with `null` if the session becomes invalid (e.g., token refresh fails).
     * @return a [Result] containing [T] upon successful login
     */
    suspend fun login(context: Context, onIdToken: (String?) -> Unit): Result<T>

    /**
     * Trigger a cached, UI-less re-authentication using stored credentials from a previous [login].
     *
     * @param onIdToken a callback to invoke with a fresh JWT ID token. The auth provider should
     *   store this callback and invoke it whenever a new token is available (e.g., on token refresh).
     *   Call with `null` if the session becomes invalid (e.g., token refresh fails).
     * @throws NotImplementedError if this provider doesn't support [loginFromCache]
     * @return a [Result] containing [T] upon successful re-auth
     */
    suspend fun loginFromCache(onIdToken: (String?) -> Unit): Result<T> {
        throw NotImplementedError("$this does not support loginFromCache")
    }

    /**
     * Trigger a logout flow, which might launch a new screen/UI.
     *
     * @param context typically an Activity which can be used to launch logout UI
     * @return a [Result] which indicates whether logout was successful
     */
    suspend fun logout(context: Context): Result<Void?>

    /**
     * Extracts a [JWT ID token](https://openid.net/specs/openid-connect-core-1_0.html#IDToken) from
     * the [T] payload.
     *
     * The [T] payload is returned from a successful [login] attempt.
     */
    fun extractIdToken(authResult: T): String
}