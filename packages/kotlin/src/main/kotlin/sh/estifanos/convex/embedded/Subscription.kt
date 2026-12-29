package sh.estifanos.convex.embedded

import android.util.Log
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.FlowCollector
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.json.JsonElement

@PublishedApi
internal fun <T> subscription(
    client: MobileConvexClientInterface,
    name: String,
    args: Map<String, Any?>?,
    deserializer: DeserializationStrategy<T>,
): Flow<Result<T>> = flow {
    collected(client, name, args, deserializer)
    awaitCancellation()
}

/** docs/spec/runtime/kotlin.yaml, Subscribed, Closed */
private suspend fun <T> FlowCollector<Result<T>>.collected(
    client: MobileConvexClientInterface,
    name: String,
    args: Map<String, Any?>?,
    deserializer: DeserializationStrategy<T>,
) {
    val mobile = client as? MobileConvexClient
    // docs/spec/mutations/optimistic.yaml, Plain
    val optimistic = mobile?.let { it.optimism to Optimism.Key(name, QueryArgs.of(args).values) }
    val lifetime = mobile?.lifetime ?: Lifetime()
    val results = lifetime.admit(optimistic?.second) { id -> Results(id, lifetime, deserializer, optimistic) }
    try {
        val handle = try {
            client.subscribe(name, args?.mapValues { it.value.toJsonElement().toString() } ?: mapOf(), results)
        } catch (error: Exception) {
            if (error is CancellationException || mobile == null) throw error
            mobile.failed { results.depositEnd(error) }
            null
        }
        try {
            while (true) emit(results.next() ?: break)
        } finally {
            handle?.cancel()
        }
    } finally {
        results.drop()
    }
}

/// docs/spec/runtime/kotlin.yaml, Subscribed, Closed; docs/spec/queries.yaml, Together
internal class Results<T>(
    val id: Long,
    private val lifetime: Lifetime,
    private val deserializer: DeserializationStrategy<T>,
    /** docs/spec/mutations/optimistic.yaml, Native */
    private val optimistic: Pair<Optimism, Optimism.Key>?,
) : QuerySubscriber, TypedSubscriber, Member {
    /// docs/spec/mutations/optimistic.yaml, Native
    private var last: Result<T>? = null

    /// docs/spec/mutations/optimistic.yaml, Native
    override val answered: Boolean
        get() = synchronized(lifetime) { last != null }

    /** docs/spec/runtime/kotlin.yaml, Subscribed, Closed */
    fun drop() {
        synchronized(lifetime) {
            lifetime.drop(id)
            last = null
            slot = Slot.Idle
        }
    }

    /** docs/spec/mutations/optimistic.yaml, Native */
    private fun answer(result: Result<T>): Boolean =
        synchronized(lifetime) { lifetime.holds(id).also { if (it) last = result } }

    /** docs/spec/runtime/kotlin.yaml, Subscribed */
    private sealed interface Slot<out T> {
        object Idle : Slot<Nothing>

        class Held<T>(val result: Result<T>) : Slot<T>

        class Parked(val taker: CancellableContinuation<Unit>) : Slot<Nothing>

        class Kept<T>(val last: Result<T>, val error: Throwable) : Slot<T>

        class Ended(val error: Throwable) : Slot<Nothing>
    }

    private var slot: Slot<T> = Slot.Idle

    /** docs/spec/runtime/kotlin.yaml, Subscribed, Closed */
    private sealed interface Take<out T> {
        class Got<T>(val result: Result<T>) : Take<T>

        class Thrown(val error: Throwable) : Take<Nothing>

        object Stopped : Take<Nothing>

        object Waits : Take<Nothing>
    }

    private fun take(taker: CancellableContinuation<Unit>?): Take<T> =
        synchronized(lifetime) {
            when (val now = slot) {
                is Slot.Held ->
                    if (!lifetime.holds(id)) Take.Stopped.also { slot = Slot.Idle }
                    else Take.Got(now.result).also { if (taker == null) slot = Slot.Idle }
                is Slot.Kept -> Take.Got(now.last).also { if (taker == null) slot = Slot.Ended(now.error) }
                is Slot.Ended -> Take.Thrown(now.error)
                Slot.Idle, is Slot.Parked ->
                    if (!lifetime.holds(id)) Take.Stopped
                    else Take.Waits.also { if (taker != null) slot = Slot.Parked(taker) }
            }
        }

    /** docs/spec/runtime/kotlin.yaml, Subscribed, Closed */
    suspend fun next(): Result<T>? {
        while (true) {
            when (val now = take(null)) {
                is Take.Got -> return now.result
                is Take.Thrown -> throw now.error
                Take.Stopped -> return null
                Take.Waits -> Unit
            }
            suspendCancellableCoroutine<Unit> { taker ->
                when (take(taker)) {
                    is Take.Got, is Take.Thrown, Take.Stopped -> taker.resume(Unit)
                    Take.Waits -> taker.invokeOnCancellation { drop() }
                }
            }
        }
    }

    /** docs/spec/runtime/kotlin.yaml, Closed */
    override fun stopped() {
        val parked = synchronized(lifetime) {
            last = null
            when (val now = slot) {
                is Slot.Parked -> now.also { slot = Slot.Idle }
                is Slot.Held -> null.also { slot = Slot.Idle }
                Slot.Idle, is Slot.Kept, is Slot.Ended -> null
            }
        }
        if (parked != null && parked.taker.isActive) parked.taker.resume(Unit)
    }

    /** docs/spec/runtime/kotlin.yaml, Subscribed; docs/spec/queries.yaml, Together */
    private fun deposit(result: Result<T>): (() -> Unit)? {
        val taker = synchronized(lifetime) {
            if (!lifetime.holds(id)) return null
            when (val now = slot) {
                is Slot.Kept, is Slot.Ended -> return null
                is Slot.Parked -> {
                    slot = Slot.Held(result)
                    now.taker
                }
                Slot.Idle, is Slot.Held -> {
                    slot = Slot.Held(result)
                    return {}
                }
            }
        }
        return { if (taker.isActive) taker.resume(Unit) }
    }

    /** docs/spec/runtime/kotlin.yaml, Subscribed, Closed */
    fun depositEnd(error: Throwable): (() -> Unit)? {
        val taker = synchronized(lifetime) {
            if (!lifetime.holds(id)) return null
            lifetime.drop(id)
            last = null
            when (val now = slot) {
                is Slot.Kept, is Slot.Ended -> return null
                is Slot.Parked -> {
                    slot = Slot.Ended(error)
                    now.taker
                }
                is Slot.Held -> {
                    slot = Slot.Kept(now.result, error)
                    null
                }
                Slot.Idle -> {
                    slot = Slot.Ended(error)
                    null
                }
            }
        }
        return { if (taker?.isActive == true) taker.resume(Unit) }
    }

    override fun onUpdate(value: String) {
        prepareDecoded { jsonApi.decodeFromString(deserializer, value) }()?.invoke()
    }

    override fun prepare(tree: JsonElement, memo: Memo): () -> (() -> Unit)? {
        val (optimism, key) = optimistic ?: return prepareDecoded { memo.decode(deserializer, tree) }
        return try {
            val data = Result.success(memo.decode(deserializer, tree))
            ({ if (answer(data)) optimism.arrived(key, tree) { deposit(data) } else null })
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
    override fun restore(): (() -> Unit)? = synchronized(lifetime) { last }?.let(::deposit)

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

    override fun depositError(message: String, value: String?): (() -> Unit)? =
        failed(Result.failure(if (value == null) ServerError(message) else ConvexError(message, value)))

    /** docs/spec/mutations/optimistic.yaml, Native */
    private fun failed(result: Result<T>): (() -> Unit)? {
        val (optimism, key) = optimistic ?: return deposit(result)
        return if (answer(result)) optimism.arrived(key, null) { deposit(result) } else null
    }

    override fun onError(message: String, value: String?) {
        depositError(message, value)?.invoke()
    }
}
