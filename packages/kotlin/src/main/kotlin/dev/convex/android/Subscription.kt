package dev.convex.android

import android.util.Log
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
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
    val results = Results(deserializer)
    val handle = client.subscribe(name, args?.mapValues { it.value.toJsonElement().toString() } ?: mapOf(), results)
    try {
        while (true) emit(results.next())
    } finally {
        handle.cancel()
    }
}

private class Results<T>(private val deserializer: DeserializationStrategy<T>) : QuerySubscriber, TypedSubscriber {
    private sealed interface Slot<out T> {
        object Idle : Slot<Nothing>

        class Held<T>(val result: Result<T>) : Slot<T>

        class Parked<T>(val taker: CancellableContinuation<Result<T>>) : Slot<T>

        class Ended<T>(val error: Throwable, val last: Result<T>?) : Slot<T>
    }

    private var slot: Slot<T> = Slot.Idle

    /** Takes what the slot holds under the lock, or parks [taker] there when it holds nothing. */
    private fun take(taker: CancellableContinuation<Result<T>>?): Slot<T> =
        synchronized(this) {
            when (val now = slot) {
                is Slot.Held -> now.also { slot = Slot.Idle }
                is Slot.Ended -> now.also { if (now.last != null) slot = Slot.Ended(now.error, null) }
                is Slot.Idle, is Slot.Parked -> now.also { if (taker != null) slot = Slot.Parked(taker) }
            }
        }

    suspend fun next(): Result<T> {
        when (val now = take(null)) {
            is Slot.Held -> return now.result
            is Slot.Ended -> return now.last ?: throw now.error
            is Slot.Idle, is Slot.Parked -> Unit
        }
        return suspendCancellableCoroutine { taker ->
            when (val now = take(taker)) {
                is Slot.Held -> taker.resume(now.result)
                is Slot.Ended -> now.last?.let(taker::resume) ?: taker.resumeWithException(now.error)
                is Slot.Idle, is Slot.Parked ->
                    taker.invokeOnCancellation {
                        synchronized(this) { if ((slot as? Slot.Parked)?.taker === taker) slot = Slot.Idle }
                    }
            }
        }
    }

    private fun send(result: Result<T>) {
        val taker = synchronized(this) {
            when (val now = slot) {
                is Slot.Ended -> return
                is Slot.Parked -> now.taker.also { slot = Slot.Idle }
                is Slot.Idle, is Slot.Held -> {
                    slot = Slot.Held(result)
                    return
                }
            }
        }
        taker.resume(result)
    }

    private fun end(error: Throwable) {
        val taker = synchronized(this) {
            when (val now = slot) {
                is Slot.Ended -> return
                is Slot.Parked -> now.taker.also { slot = Slot.Ended(error, null) }
                is Slot.Held -> null.also { slot = Slot.Ended(error, now.result) }
                is Slot.Idle -> null.also { slot = Slot.Ended(error, null) }
            }
        }
        taker?.resumeWithException(error)
    }

    override fun onUpdate(value: String) {
        decoded { jsonApi.decodeFromString(deserializer, value) }()
    }

    override fun decoded(tree: JsonElement, memo: Memo): () -> Unit = decoded { memo.decode(deserializer, tree) }

    private fun decoded(decode: () -> T): () -> Unit {
        try {
            val data = decode()
            return { send(Result.success(data)) }
        } catch (e: Throwable) {
            // Don't catch when https://github.com/mozilla/uniffi-rs/issues/2194 is fixed.
            val message = "error handling data from FFI"
            // A decoding failure's message quotes the answer's JSON, which may hold a code or a
            // sealed value's plaintext (docs/spec/fields/sealed.yaml, Recorded).
            Log.e("QuerySubscriber.onUpdate", "$message: ${e::class.java.name}")
            return { end(CancellationException(message, e)) }
        }
    }

    override fun onEmbeddedError(error: ClientException.EmbeddedException) {
        send(Result.failure(ServerError.from(error)))
    }

    override fun onError(message: String, value: String?) {
        if (value == null) {
            send(Result.failure(ServerError(message)))
        } else {
            send(Result.failure(ConvexError(message, value)))
        }
    }
}
