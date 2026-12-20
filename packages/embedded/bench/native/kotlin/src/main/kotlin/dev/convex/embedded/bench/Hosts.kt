package dev.convex.embedded.bench

import android.app.Activity
import android.os.Bundle
import android.os.Process
import android.os.SystemClock
import android.util.Log
import sh.estifanos.convex.embedded.ConvexClient
import sh.estifanos.convex.embedded.EmbeddedStore
import sh.estifanos.convex.embedded.MobileConvexClient
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

private const val MARK = "convex-embedded-diagnostics"
private const val TAG = "ConvexEmbeddedBench"
private const val LETTERS = "abcdefghijklmnopqrstuvwxyz"
private const val SEED = 20260924

/**
 * The host comparison's Kotlin side (`packages/embedded/bench/native/diagnose.ts android --hosts`):
 * the workloads, sizes and seed of `packages/embedded/bench/native/hosts.ts`, each logged as the
 * line it logs, on the main thread, then `done`.
 */
class Hosts : Activity() {
    private val scope = CoroutineScope(Dispatchers.Main)
    private var at = 0

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        scope.launch {
            val path = "hosts-${System.currentTimeMillis()}.store"
            try {
                run(path)
            } catch (error: Throwable) {
                val detail = buildJsonObject {
                    put("workload", "hosts")
                    put("detail", error.stackTraceToString())
                }
                Log.i(TAG, "$MARK error $detail")
            }
            File(File(filesDir, "convex-embedded"), path).deleteRecursively()
            Log.i(TAG, "$MARK done")
        }
    }

    private suspend fun run(path: String) {
        val started = clock()
        val before = Read.now()
        val client = ConvexClient("") { url, id, subscriber ->
            MobileConvexClient(url, id, subscriber, EmbeddedStore.open(this, path))
        }
        first(client, 1)
        val launched = (SystemClock.uptimeMillis() - Process.getStartUptimeMillis()) * 1000.0
        line("open", 1, before, listOf(clock() - started), launched)
        val id = client.mutation<String>("notes:create")
        measure("keystroke", 200) { client.mutation("notes:type", mapOf("id" to id, "text" to letter())) }
        watched(client, id)
        val list = client.mutation<String>("notes:create")
        var n = 0.0
        measure("append", 200) { client.mutation("notes:append", mapOf("id" to list, "n" to n++)) }
        for (card in 0 until 50) {
            val args = mutableMapOf<String, Any?>("n" to card.toDouble())
            if (card % 2 == 0) args["note"] = "note $card"
            client.mutation<String>("cards:seed", args)
        }
        measure("page", 100) { first(client, 50) }
        client.close()
    }

    private fun letter(): String = LETTERS[(SEED + at++) % LETTERS.length].toString()

    /** `cards:page`'s first answer, its subscription then ended. */
    private suspend fun first(client: ConvexClient, limit: Int) {
        client.subscribe<JsonElement>("cards:page", mapOf("limit" to limit.toDouble())).first().getOrThrow()
    }

    /** Each keystroke timed from its call to the subscription's value holding it reaching this thread. */
    private suspend fun watched(client: ConvexClient, id: String) {
        var text: String? = null
        var wanted: Pair<String?, CompletableDeferred<Unit>>? = null
        fun until(want: String?): CompletableDeferred<Unit> {
            val done = CompletableDeferred<Unit>()
            val held = text
            if (held != null && (want == null || want == held)) done.complete(Unit) else wanted = want to done
            return done
        }
        val collector = scope.launch {
            client.subscribe<String?>("notes:text", mapOf("id" to id)).collect { result ->
                val value = result.getOrThrow() ?: ""
                text = value
                val (want, done) = wanted ?: return@collect
                if (want == null || want == value) {
                    wanted = null
                    done.complete(Unit)
                }
            }
        }
        try {
            until(null).await()
            measure("watched", 100) {
                val typed = letter()
                val answered = until((text ?: "") + typed)
                client.mutation("notes:type", mapOf("id" to id, "text" to typed))
                // docs/spec/mutations/settlement.yaml, Answered
                check(answered.isCompleted) { "notes:type returned before notes:text delivered its landing" }
                answered.await()
            }
        } finally {
            collector.cancel()
        }
    }

    private suspend fun measure(workload: String, ops: Int, op: suspend () -> Unit) {
        val samples = ArrayList<Double>(ops)
        val before = Read.now()
        repeat(ops) {
            val started = clock()
            op()
            samples.add(clock() - started)
        }
        line(workload, ops, before, samples)
    }

    private fun line(workload: String, ops: Int, before: Read, samples: List<Double>, launched: Double? = null) {
        val after = Read.now()
        val sorted = samples.sorted()
        fun quantile(q: Double) = sorted[minOf(sorted.size - 1, (q * sorted.size).toInt())]
        fun delta(at: Int) = after.tally[at] - before.tally[at]
        val fields = buildJsonObject {
            put("hosts", true)
            put("host", "kotlin")
            put("seed", SEED)
            put("workload", workload)
            put("ops", ops)
            put("calls", delta(0))
            put("gives", delta(1))
            put("turns", delta(2))
            put("bytesIn", delta(3))
            put("bytesOut", delta(4))
            put("coreNs", delta(5))
            put("processNs", delta(6))
            put("threadNs", delta(7))
            put("medianUs", quantile(0.5))
            put("p90Us", quantile(0.9))
            if (launched != null) put("launchedUs", JsonPrimitive(launched))
            putJsonObject("memory") {
                put("current", after.current)
                put("peak", after.peak)
            }
        }
        Log.i(TAG, "$MARK $fields")
    }

    private fun clock(): Double = System.nanoTime() / 1000.0

    /** The counts, this thread's CPU time last among them, and `VmRSS` and `VmHWM` in bytes. */
    private class Read(val tally: LongArray, val current: Double, val peak: Double) {
        companion object {
            fun now(): Read {
                val tally = Tally.read()
                val status = File("/proc/self/status").readLines()
                fun kb(name: String) =
                    status.firstOrNull { it.startsWith("$name:") }?.split(Regex("\\s+"))?.getOrNull(1)?.toDouble()?.times(1024) ?: 0.0
                return Read(tally, kb("VmRSS"), kb("VmHWM"))
            }
        }
    }
}
