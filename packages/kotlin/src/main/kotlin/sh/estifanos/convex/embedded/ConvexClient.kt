// Copyright 2024 Convex, Inc. Licensed under the Apache License, Version 2.0 (LICENSE).
// Modified by Estifanos, LLC from https://github.com/get-convex/convex-mobile/blob/main/android/convexmobile/src/main/java/dev/convex/android/ConvexClient.kt:
// the package is sh.estifanos.convex.embedded, calls run over the device's EmbeddedStore, and the
// client gains flush, clear, close, the peers flow, the connection, protocol and failure flows, and
// optimistic updates. See NOTICE.

package sh.estifanos.convex.embedded

import android.content.Context
import android.util.Log
import sh.estifanos.convex.embedded.wire.CallKind
import sh.estifanos.convex.embedded.wire.Paused
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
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
import kotlinx.coroutines.withContext
import kotlinx.serialization.Contextual
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.modules.SerializersModule
import kotlinx.serialization.modules.contextual
import kotlinx.serialization.serializer

/// docs/spec/runtime/kotlin.yaml, Shape
private const val LIBRARY_VERSION = "0.0.0"

@PublishedApi
internal val jsonApi = Json {
    ignoreUnknownKeys = true
    allowSpecialFloatingPointValues = true
    // docs/spec/runtime/kotlin.yaml, Shape
    serializersModule =
        SerializersModule {
            contextual(Int64ToIntDecoder)
            contextual(Int64ToLongDecoder)
            contextual(Float64ToFloatDecoder)
            contextual(Float64ToDoubleDecoder)
        }
}

/// docs/spec/runtime/kotlin.yaml, Shape
typealias Int64 = @Serializable(Int64ToLongDecoder::class) Long
/// docs/spec/runtime/kotlin.yaml, Shape
typealias Float64 = @Serializable(Float64ToDoubleDecoder::class) Double
/// docs/spec/runtime/kotlin.yaml, Shape
typealias Int32 = @Serializable(Int64ToIntDecoder::class) Int
/// docs/spec/runtime/kotlin.yaml, Shape
typealias Float32 = @Serializable(Float64ToFloatDecoder::class) Float
/// docs/spec/runtime/kotlin.yaml, Shape
typealias ConvexNum = Contextual

/// docs/spec/runtime/kotlin.yaml, Shape, Placed, First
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
            connectionRetries = if (deploymentUrl.isEmpty()) 1 else 0,
            inflightMutations = 0,
            inflightActions = 0,
        )
    )
    private val _protocolFlow = MutableStateFlow(ProtocolState.CURRENT)
    private val _failureFlow = MutableStateFlow<ConvexError?>(null)
    private val _pausedFlow = MutableStateFlow<Paused?>(null)
    private val _localStateFlow = MutableStateFlow<LocalState>(LocalState.Idle)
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

        override fun onFailureChange(failure: ConvexError?) {
            _failureFlow.value = failure
        }

        override fun onPausedChange(paused: Paused?) {
            _pausedFlow.value = paused
        }

        override fun onLocalChange(state: LocalState) {
            _localStateFlow.value = state
        }
    }

    @PublishedApi
    internal val ffiClient =
        ffiClientFactory(
            deploymentUrl,
            "kotlin-$LIBRARY_VERSION",
            webSocketStateSubscriber
        )

    /// docs/spec/runtime/kotlin.yaml, Marshalled
    @PublishedApi
    internal suspend fun result(
        kind: CallKind,
        name: String,
        args: Map<String, Any?>?,
        optimisticUpdate: (OptimisticLocalStore.() -> Unit)? = null,
    ): JsonElement {
        val encoded = args?.mapValues { it.value.toJsonElement().toString() } ?: mapOf()
        val client = ffiClient
        if (client is MobileConvexClient) return client.run(kind, name, encoded, optimisticUpdate)
        return jsonApi.parseToJsonElement(
            when {
                kind != CallKind.Mutation -> client.action(name, encoded)
                optimisticUpdate != null -> client.mutation(name, encoded, optimisticUpdate)
                else -> client.mutation(name, encoded)
            },
        )
    }

    /// docs/spec/runtime/kotlin.yaml, Socket, First
    val webSocketStateFlow: StateFlow<WebSocketState> = _webSocketStateFlow.asStateFlow()

    /// docs/spec/sync/status.yaml, Hosts; docs/spec/patterns.yaml, Readable;
    /// docs/spec/runtime/kotlin.yaml, First
    val connectionStateFlow: StateFlow<ConnectionState> = _connectionStateFlow.asStateFlow()

    /// docs/spec/sync/status.yaml, Hosts, Protocol
    val protocolFlow: StateFlow<ProtocolState> = _protocolFlow.asStateFlow()

    /// docs/spec/sync/status.yaml, Hosts, Failed
    val failureFlow: StateFlow<ConvexError?> = _failureFlow.asStateFlow()

    /// docs/spec/sync/status.yaml, Paused
    val pausedFlow: StateFlow<Paused?> = _pausedFlow.asStateFlow()

    /// docs/spec/runtime/client.yaml, Persisted; docs/spec/patterns.yaml, Readable;
    /// docs/spec/sync/status.yaml, Hosts
    val localStateFlow: StateFlow<LocalState> = _localStateFlow.asStateFlow()

    /// docs/spec/runtime/kotlin.yaml, Peers; docs/spec/sync/peers.yaml, Observed
    val peersFlow: Flow<PeersState> = flow {
        val client = ffiClient
        if (client is MobileConvexClient) emitAll(client.peers())
    }

    /// docs/spec/runtime/kotlin.yaml, Transitioned
    val transitionFlow: Flow<Unit> = flow {
        val client = ffiClient
        if (client is MobileConvexClient) emitAll(client.transitions())
    }

    /** docs/spec/sync/peers.yaml, Observed */
    val keysFlow: Flow<sh.estifanos.convex.embedded.wire.KeysReport> = flow {
        val client = ffiClient
        if (client is MobileConvexClient) emitAll(client.keys())
    }

    /// docs/spec/runtime/kotlin.yaml, Subscribed; docs/spec/queries/watches.yaml, Online, Transition
    inline fun <reified T> subscribe(
        name: String, args: Map<String, Any?>? = null
    ): Flow<Result<T>> = subscription(ffiClient, name, args, jsonApi.serializersModule.serializer<T>())

    /// docs/spec/runtime/kotlin.yaml, Placed, Thrown
    suspend inline fun <reified T> action(name: String, args: Map<String, Any?>? = null): T {
        try {
            val result = result(CallKind.Action, name, args)
            try {
                return jsonApi.decodeFromJsonElement<T>(result)
            } catch (e: Throwable) {
                val message =
                    "Failed to decode JSON, ensure you're using types compatible with Convex in your return value"
                throw ConvexError(message, embeddedData("EMBEDDED_INVALID_ARGUMENT", message), e as? Exception)
            }
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Shape
    @JvmName("voidAction")
    suspend fun action(name: String, args: Map<String, Any?>? = null) {
        try {
            result(CallKind.Action, name, args)
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Placed, Thrown, Optimistic; docs/spec/mutations/optimistic.yaml, Native
    suspend inline fun <reified T> mutation(
        name: String,
        args: Map<String, Any?>? = null,
        noinline optimisticUpdate: (OptimisticLocalStore.() -> Unit)? = null,
    ): T {
        try {
            val result = result(CallKind.Mutation, name, args, optimisticUpdate)
            try {
                return jsonApi.decodeFromJsonElement<T>(result)
            } catch (e: Throwable) {
                val message =
                    "Failed to decode JSON, ensure you're using types compatible with Convex in your return value"
                throw ConvexError(message, embeddedData("EMBEDDED_INVALID_ARGUMENT", message), e as? Exception)
            }
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Shape, Optimistic; docs/spec/mutations/optimistic.yaml, Native
    @JvmName("voidMutation")
    suspend fun mutation(
        name: String,
        args: Map<String, Any?>? = null,
        optimisticUpdate: (OptimisticLocalStore.() -> Unit)? = null,
    ) {
        try {
            result(CallKind.Mutation, name, args, optimisticUpdate)
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /// docs/spec/runtime/kotlin.yaml, First; docs/spec/runtime/calls.yaml, Store
    suspend fun flush() {
        try {
            ffiClient.flush()
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Cleared, First
    suspend fun clear() {
        try {
            ffiClient.clear()
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Uploaded
    suspend fun upload(url: String, bytes: ByteArray, contentType: String): String {
        try {
            return ffiClient.upload(url, bytes, contentType)
        } catch (e: ClientException) {
            throw e.toError()
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Closed
    suspend fun close() {
        try {
            ffiClient.close()
        } catch (e: ClientException) {
            throw e.toError()
        }
    }
}

/// docs/spec/runtime/kotlin.yaml, Signed
class ConvexClientWithAuth<T>(
    deploymentUrl: String,
    private val authProvider: AuthProvider<T>,
    private val coroutineScope: CoroutineScope = CoroutineScope(SupervisorJob()),
    exporter: SpanExporter? = null,
    ffiClientFactory: (deploymentUrl: String, clientId: String, webSocketSocketStateSubscriber: WebSocketStateSubscriber?) -> MobileConvexClientInterface =
        { url, id, subscriber -> MobileConvexClient(url, id, subscriber, exporter = exporter) }
) : ConvexClient(deploymentUrl, exporter, ffiClientFactory) {
    private val _authState = MutableStateFlow<AuthState<T>>(AuthState.Unauthenticated())
    /// docs/spec/runtime/kotlin.yaml, Signed
    private val owner = Mutex()
    private var auth: Auth<T> = Auth.SignedOut()
    /// docs/spec/runtime/kotlin.yaml, Signed
    private var refresh: Deferred<Result<T>>? = null

    /// docs/spec/runtime/kotlin.yaml, Signed
    private sealed interface Auth<T> {
        class SignedOut<T> : Auth<T>

        class Asked<T>(val previous: Auth<T>, val shown: AuthState<T>) : Auth<T>

        class SignedIn<T>(val bridge: AuthTokenProviderBridge, val data: T) : Auth<T>
    }

    /// docs/spec/runtime/kotlin.yaml, Signed
    val authState: StateFlow<AuthState<T>> = _authState

    /// docs/spec/runtime/kotlin.yaml, Signed
    suspend fun login(context: Context): Result<T> =
        loginWithStrategy { cb -> authProvider.login(context, cb) }

    /// docs/spec/runtime/kotlin.yaml, Signed
    suspend fun loginFromCache(): Result<T> =
        loginWithStrategy { cb -> fromCache(cb) }

    /// docs/spec/runtime/kotlin.yaml, Signed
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
                        fromCache(idTokenHandler).getOrNull()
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
                        Log.e("ConvexClientWithAuth", lines.caught("Error clearing the previous login", error), lines.whole(error))
                    }
                }
                auth = Auth.SignedOut()
                _authState.value = AuthState.Unauthenticated()
            }
        }
        return result
    }

    private val lines by lazy { Lines(EmbeddedContext.applicationOrNull) }

    /// docs/spec/runtime/kotlin.yaml, Signed
    private suspend fun fromCache(onIdToken: (String?) -> Unit): Result<T> =
        owner.withLock {
            refresh ?: coroutineScope.async {
                try {
                    authProvider.loginFromCache(onIdToken)
                } finally {
                    withContext(NonCancellable) { owner.withLock { refresh = null } }
                }
            }.also { refresh = it }
        }.await()

    /// docs/spec/runtime/kotlin.yaml, Signed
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
                    Log.e("ConvexClientWithAuth", lines.caught("Error handling token refresh", e), lines.whole(e))
                    auth = Auth.SignedOut()
                    _authState.value = AuthState.Unauthenticated()
                }
            }
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Signed
    private class AuthTokenProviderBridge(
        private val token: String?,
        val getValidToken: suspend () -> String?
    ) : AuthTokenProvider {
        override suspend fun fetchToken(forceRefresh: Boolean): String? =
            if (forceRefresh) getValidToken() else token
    }
}

/// docs/spec/runtime/kotlin.yaml, Shape
sealed class AuthState<T> {
    /// docs/spec/runtime/kotlin.yaml, Shape
    data class Authenticated<T>(val userInfo: T) : AuthState<T>()

    /// docs/spec/runtime/kotlin.yaml, Shape
    class Unauthenticated<T> : AuthState<T>()

    /// docs/spec/runtime/kotlin.yaml, Shape
    class AuthLoading<T> : AuthState<T>()
}

/// docs/spec/runtime/kotlin.yaml, Shape
interface AuthProvider<T> {
    /// docs/spec/runtime/kotlin.yaml, Shape
    suspend fun login(context: Context, onIdToken: (String?) -> Unit): Result<T>

    /// docs/spec/runtime/kotlin.yaml, Shape
    suspend fun loginFromCache(onIdToken: (String?) -> Unit): Result<T> {
        throw NotImplementedError("$this does not support loginFromCache")
    }

    /// docs/spec/runtime/kotlin.yaml, Shape
    suspend fun logout(context: Context): Result<Void?>

    /// docs/spec/runtime/kotlin.yaml, Shape
    fun extractIdToken(authResult: T): String
}