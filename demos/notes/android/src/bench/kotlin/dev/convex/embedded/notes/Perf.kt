package dev.convex.embedded.notes

import android.os.SystemClock
import android.util.Log
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** The latencies and write sizes the bench build logs under `perf`, which the p2p harness reads. */
object Perf {
    private const val TAG = "perf"

    fun bytes(name: String, args: Map<String, Any?>) {
        Log.i(TAG, "write $name ${Json.encodeToString(JsonElement.serializer(), json(args)).encodeToByteArray().size} bytes")
    }

    private fun json(value: Any?): JsonElement =
        when (value) {
            null -> JsonNull
            is JsonElement -> value
            is Map<*, *> -> JsonObject(value.entries.associate { it.key.toString() to json(it.value) })
            is List<*> -> JsonArray(value.map(::json))
            is Boolean -> JsonPrimitive(value)
            is Number -> JsonPrimitive(value)
            else -> JsonPrimitive(value.toString())
        }

    fun watch(name: String, since: Long) {
        Log.i(TAG, "watch $name ${"%.2f".format((SystemClock.elapsedRealtimeNanos() - since) / 1e6)} ms")
    }
}
