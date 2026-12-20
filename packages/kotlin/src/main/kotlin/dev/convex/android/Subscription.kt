package dev.convex.android

import android.util.Log
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.json.JsonElement

@PublishedApi
internal fun <T> subscription(
    client: MobileConvexClientInterface,
    name: String,
    args: Map<String, Any?>?,
    deserializer: DeserializationStrategy<T>,
): Flow<Result<T>> = flow {
    // docs/spec/mutations/optimistic.yaml, Plain
    val optimism = (client as? MobileConvexClient)?.optimism
    val key = Optimism.Key(name, QueryArgs.of(args).values)
    val results = Results(deserializer, optimism?.let { it to key })
    if (optimism != null) withContext(Dispatchers.Main.immediate) { optimism.subscribe(key, results) }
    try {
        val handle = client.subscribe(name, args?.mapValues { it.value.toJsonElement().toString() } ?: mapOf(), results)
        try {
            while (true) emit(results.next())
        } finally {
            handle.cancel()
        }
    } finally {
        if (optimism != null) withContext(NonCancellable + Dispatchers.Main.immediate) { optimism.unsubscribe(key, results) }
    }
}

/// docs/spec/runtime/kotlin.yaml, Subscribed; docs/spec/queries/watches.yaml, Transition
private class Results<T>(
    private val deserializer: DeserializationStrategy<T>,
    /** docs/spec/mutations/optimistic.yaml, Native */
    private val optimistic: Pair<Optimism, Optimism.Key>?,
) : QuerySubscriber, TypedSubscriber, OptimisticSink {
    /// docs/spec/mutations/optimistic.yaml, Native
    private var last: Result<T>? = null

    /// docs/spec/mutations/optimistic.yaml, Native
    override val answered: Boolean
        get() = last?.isSuccess == true

    private sealed interface Slot<out T> {
        object Idle : Slot<Nothing>

        class Held<T>(val result: Result<T>) : Slot<T>

        class Parked(val taker: CancellableContinuation<Unit>) : Slot<Nothing>

        class Kept<T>(val last: Result<T>, val error: Throwable) : Slot<T>

        class Ended(val error: Throwable) : Slot<Nothing>
    }

    private var slot: Slot<T> = Slot.Idle

    private fun take(taker: CancellableContinuation<Unit>?): Slot<T> =
        synchronized(this) {
            if (taker == null) {
                when (val now = slot) {
                    is Slot.Held -> now.also { slot = Slot.Idle }
                    is Slot.Kept -> now.also { slot = Slot.Ended(now.error) }
                    is Slot.Ended, Slot.Idle, is Slot.Parked -> now
                }
            } else {
                when (val now = slot) {
                    is Slot.Held, is Slot.Kept, is Slot.Ended -> now
                    Slot.Idle, is Slot.Parked -> now.also { slot = Slot.Parked(taker) }
                }
            }
        }

    suspend fun next(): Result<T> {
        while (true) {
            when (val now = take(null)) {
                is Slot.Held -> return now.result
                is Slot.Kept -> return now.last
                is Slot.Ended -> throw now.error
                Slot.Idle, is Slot.Parked -> Unit
            }
            suspendCancellableCoroutine<Unit> { taker ->
                when (take(taker)) {
                    is Slot.Held, is Slot.Kept, is Slot.Ended -> taker.resume(Unit)
                    Slot.Idle, is Slot.Parked ->
                        taker.invokeOnCancellation {
                            synchronized(this) { if ((slot as? Slot.Parked)?.taker === taker) slot = Slot.Idle }
                        }
                }
            }
        }
    }

    private fun deposit(result: Result<T>): (() -> Unit)? {
        val taker = synchronized(this) {
            when (val now = slot) {
                is Slot.Kept, is Slot.Ended -> return null
                is Slot.Parked -> {
                    slot = Slot.Held(result)
                    now.taker
                }
                Slot.Idle, is Slot.Held -> {
                    slot = Slot.Held(result)
                    return null
                }
            }
        }
        return { if (taker.isActive) taker.resume(Unit) }
    }

    private fun depositEnd(error: Throwable): (() -> Unit)? {
        val taker = synchronized(this) {
            when (val now = slot) {
                is Slot.Kept, is Slot.Ended -> return null
                is Slot.Parked -> {
                    slot = Slot.Ended(error)
                    now.taker
                }
                is Slot.Held -> {
                    slot = Slot.Kept(now.result, error)
                    return null
                }
                Slot.Idle -> {
                    slot = Slot.Ended(error)
                    return null
                }
            }
        }
        return { if (taker.isActive) taker.resume(Unit) }
    }

    override fun onUpdate(value: String) {
        prepareDecoded { jsonApi.decodeFromString(deserializer, value) }()?.invoke()
    }

    override fun prepare(tree: JsonElement, memo: Memo): () -> (() -> Unit)? {
        val (optimism, key) = optimistic ?: return prepareDecoded { memo.decode(deserializer, tree) }
        return try {
            val data = Result.success(memo.decode(deserializer, tree))
            ({
                last = data
                optimism.arrived(key, tree) { deposit(data) }
            })
        } catch (e: Throwable) {
            prepareDecoded { throw e }
        }
    }

    /** docs/spec/mutations/optimistic.yaml, Native */
    override fun show(tree: JsonElement): (() -> Unit)? =
        try {
            deposit(Result.success(jsonApi.decodeFromJsonElement(deserializer, tree)))
        } catch (_: IllegalArgumentException) {
            null
        }

    /** docs/spec/mutations/optimistic.yaml, Native */
    override fun restore(): (() -> Unit)? = last?.let(::deposit)

    private fun prepareDecoded(decode: () -> T): () -> (() -> Unit)? =
        try {
            val data = decode()
            ({ deposit(Result.success(data)) })
        } catch (e: Throwable) {
            // docs/spec/runtime/kotlin.yaml, Subscribed
            val message = "error handling data from FFI"
            // docs/spec/runtime/kotlin.yaml, Subscribed
            Log.e("QuerySubscriber.onUpdate", "$message: ${e::class.java.name}")
            ({ depositEnd(CancellationException(message, e)) })
        }

    override fun depositEmbeddedError(error: ClientException.EmbeddedException): (() -> Unit)? =
        failed(Result.failure(ServerError.from(error)))

    override fun depositError(message: String, value: String?): (() -> Unit)? =
        failed(Result.failure(if (value == null) ServerError(message) else ConvexError(message, value)))

    /** docs/spec/mutations/optimistic.yaml, Native */
    private fun failed(result: Result<T>): (() -> Unit)? {
        val (optimism, key) = optimistic ?: return deposit(result)
        last = result
        return optimism.arrived(key, null) { deposit(result) }
    }

    override fun onError(message: String, value: String?) {
        depositError(message, value)?.invoke()
    }
}
