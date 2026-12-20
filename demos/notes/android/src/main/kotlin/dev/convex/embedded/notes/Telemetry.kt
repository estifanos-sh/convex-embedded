package dev.convex.embedded.notes

import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.provider.Settings
import sh.estifanos.convex.embedded.ExportedSpan
import sh.estifanos.convex.embedded.SpanBuilder
import sh.estifanos.convex.embedded.SpanExporter
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/**
 * The client's span exporter for the demo: each finished span is kept and posted in batches to the
 * deployment's `<site>/telemetry` over `HttpURLConnection`, never through the embedded client, so
 * what it sends never moves what it measures. A batch leaves when a replication turn ends, when it
 * holds 64 spans, or when the app's UI is hidden; one request is in flight at a time on its own
 * thread, which alone holds its state.
 */
class Telemetry(site: String, deployment: String, context: Context) : SpanExporter {
    private val endpoint = URL("$site/telemetry")
    private val origin = mapOf(
        "platform" to JsonPrimitive("android"),
        "device" to JsonPrimitive(Settings.Secure.getString(context.contentResolver, Settings.Secure.ANDROID_ID) ?: "android"),
        "build" to JsonPrimitive(BuildConfig.VERSION_NAME),
        "deployment" to JsonPrimitive(deployment),
    )
    private val thread = Executors.newSingleThreadExecutor { Thread(it, "notes-telemetry") }
    private val kept = ArrayList<JsonElement>()

    init {
        context.applicationContext.registerComponentCallbacks(object : ComponentCallbacks2 {
            override fun onTrimMemory(level: Int) {
                if (level == ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN) flush()
            }

            override fun onConfigurationChanged(newConfig: Configuration) = Unit

            @Deprecated("Deprecated in Java")
            override fun onLowMemory() = Unit
        })
    }

    override fun spanBuilder(spanName: String): SpanBuilder = Builder(spanName)

    /** Posts what is kept now. */
    fun flush() {
        thread.execute { post() }
    }

    private fun finish(span: JsonElement, turn: Boolean) {
        thread.execute {
            kept.add(span)
            if (turn || kept.size >= 64) post()
        }
    }

    /** On the telemetry thread, which runs one post at a time. */
    private fun post() {
        if (kept.isEmpty()) return
        val body = JsonObject(origin + ("spans" to JsonArray(kept.toList())))
        kept.clear()
        runCatching {
            val connection = when (val opened = endpoint.openConnection()) {
                is HttpURLConnection -> opened
                else -> return@runCatching
            }
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.setRequestProperty("Content-Type", "text/plain")
            connection.outputStream.use { it.write(body.toString().toByteArray()) }
            connection.responseCode
            connection.disconnect()
        }
    }

    private fun json(value: Any): JsonElement = when (value) {
        is String -> JsonPrimitive(value)
        is Number -> JsonPrimitive(value)
        is Boolean -> JsonPrimitive(value)
        is List<*> -> JsonArray(value.map { JsonPrimitive(it.toString()) })
        else -> JsonPrimitive(value.toString())
    }

    private fun pairs(attributes: Map<String, JsonElement>): JsonArray =
        JsonArray(attributes.map { (key, value) -> JsonObject(mapOf("key" to JsonPrimitive(key), "value" to value)) })

    private inner class Builder(private val name: String) : SpanBuilder {
        private var start = 0L
        private val attributes = LinkedHashMap<String, JsonElement>()

        override fun setParent(parent: ExportedSpan): SpanBuilder = this

        override fun setStartTimestamp(startTimestamp: Long, unit: TimeUnit): SpanBuilder {
            start = unit.toMicros(startTimestamp)
            return this
        }

        override fun setAttribute(key: String, value: Any): SpanBuilder {
            attributes[key] = json(value)
            return this
        }

        override fun startSpan(): ExportedSpan = Recorded(name, start, attributes)
    }

    private inner class Recorded(
        private val name: String,
        private val start: Long,
        private val attributes: LinkedHashMap<String, JsonElement>,
    ) : ExportedSpan {
        private var error: String? = null
        private val events = ArrayList<JsonElement>()

        override fun setAttribute(key: String, value: Any): ExportedSpan {
            attributes[key] = json(value)
            return this
        }

        override fun addEvent(name: String, attributes: Map<String, Any>, timestamp: Long, unit: TimeUnit): ExportedSpan {
            events.add(JsonObject(mapOf(
                "name" to JsonPrimitive(name),
                "offset" to JsonPrimitive((unit.toMicros(timestamp) - start) / 1000.0),
                "attributes" to pairs(attributes.mapValues { json(it.value) }),
            )))
            return this
        }

        override fun setError(description: String): ExportedSpan {
            error = description
            return this
        }

        override fun end(timestamp: Long, unit: TimeUnit) {
            val fields = mutableMapOf(
                "name" to JsonPrimitive(name),
                "start" to JsonPrimitive(start / 1000.0),
                "end" to JsonPrimitive(unit.toMicros(timestamp) / 1000.0),
                "attributes" to pairs(attributes),
                "events" to JsonArray(events.toList()),
            )
            error?.let { fields["error"] = JsonPrimitive(it) }
            finish(JsonObject(fields), name == "remote.tick")
        }
    }
}
