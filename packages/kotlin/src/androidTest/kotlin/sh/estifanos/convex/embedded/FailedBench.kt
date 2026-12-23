package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.wire.Cause
import sh.estifanos.convex.embedded.wire.Failure
import sh.estifanos.convex.embedded.wire.Outcome
import sh.estifanos.convex.embedded.wire.Paused
import sh.estifanos.convex.embedded.wire.Settlement
import sh.estifanos.convex.embedded.wire.TickEvent
import android.content.ContextWrapper
import android.content.pm.ApplicationInfo
import android.os.Handler
import android.os.Looper
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.lang.ref.WeakReference
import java.util.Collections
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import kotlin.concurrent.thread
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.resume
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.encoding.Decoder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith

/// docs/spec/runtime/kotlin.yaml, Subscribed, Closed
@RunWith(AndroidJUnit4::class)
class FailedBench {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val main = Handler(Looper.getMainLooper())
    private val heard: MutableList<String> = Collections.synchronizedList(ArrayList())

    @Test
    fun failedOpenEndsInATransition() = rows {
        val client = client(null)
        failure(client)
        assertEquals(listOf("failure", "transition"), heard.toList())
    }

    @Test
    fun cancelAfterEnqueueHandsNothing() = rows {
        val gate = Gate()
        val client = client(gate)
        val collecting = launch(gate) { collect(client, null) }
        gate.then { collecting.cancel() }
        barrier()
        assertEquals(emptyList<String>(), heard.toList())
    }

    @Test
    fun cancelOneOfTwoHandsTheOther() = rows {
        val gate = Gate()
        val client = client(gate)
        val failed = CompletableDeferred<Unit>()
        val cancelled = launch(gate) { collect(client, null) }
        launch(Dispatchers.Main.immediate) { collect(client, failed) }
        gate.then { cancelled.cancel() }
        failed.await()
        barrier()
        assertEquals(listOf("failure", "transition"), heard.toList())
    }

    @Test
    fun closeAfterEnqueueHandsNothing() = rows {
        val gate = Gate(enqueues = 2)
        val client = client(gate)
        launch(gate) { collect(client, null) }
        launch(gate) { collect(client, null) }
        gate.then { client.close() }
        barrier()
        assertEquals(emptyList<String>(), heard.toList())
        failure(client)
        assertEquals(listOf("failure", "transition"), heard.toList())
    }

    @Test
    fun closeWhileOpeningHandsNothing() = rows {
        val closed = CountDownLatch(1)
        val clients = CompletableDeferred<MobileConvexClient>()
        val gate = Gate(enqueues = 2, opening = { thread { runBlocking { clients.await().close() }; closed.countDown() } }, held = closed)
        val client = client(gate)
        clients.complete(client)
        launch(gate) { collect(client, null) }
        launch(gate) { collect(client, null) }
        gate.then {}
        barrier()
        assertEquals(emptyList<String>(), heard.toList())
        failure(client)
        assertEquals(listOf("failure", "transition"), heard.toList())
    }

    @Test
    fun closeDiscardsAHeldResult() = runBlocking {
        val lifetime = Lifetime()
        val results = held(lifetime)
        for (member in lifetime.close()) member.stopped()
        assertEquals(null, results.next())
    }

    @Test
    fun cancelDiscardsAHeldResult() = runBlocking {
        val lifetime = Lifetime()
        val results = held(lifetime)
        lifetime.drop(results.id)
        assertEquals(null, results.next())
    }

    @Test
    fun aFailureHandsAHeldResultBeforeItself() = runBlocking {
        val lifetime = Lifetime()
        val results = held(lifetime)
        results.depositEnd(IllegalStateException("ended"))?.invoke()
        for (member in lifetime.close()) member.stopped()
        assertEquals(listOf("a"), results.next()?.getOrNull())
        assertEquals("ended", runCatching { results.next() }.exceptionOrNull()?.message)
    }

    @Test
    fun anEndedSubscriptionKeepsNoAnswer() = runBlocking {
        for (end in listOf("cancel", "close", "failure")) {
            val lifetime = Lifetime()
            val key = Optimism.Key("notes:get", emptyMap())
            val results = lifetime.admit(key) { Results(it, lifetime, String.serializer(), Optimism(lifetime) to key) }
            results.depositError("refused", null)?.invoke()
            assertEquals(end, true, results.answered)
            when (end) {
                "cancel" -> results.drop()
                "close" -> for (member in lifetime.close()) member.stopped()
                else -> results.depositEnd(IllegalStateException("ended"))
            }
            assertEquals(end, false, results.answered)
            assertEquals(end, null, results.depositError("late", null))
            assertEquals(end, false, results.answered)
        }
    }

    @Test
    fun aDroppedSubscriptionReleasesItsBufferedValue() = runBlocking {
        for (end in listOf("buffered", "failed")) {
            val lifetime = Lifetime()
            val made = Made()
            val results = lifetime.admit(null) { Results(it, lifetime, made, null) }
            results.onUpdate("\"a\"")
            if (end == "failed") results.depositEnd(IllegalStateException("ended"))?.invoke()
            results.drop()
            assertEquals(end, true, made.gone())
            assertEquals(end, null, results.next())
        }
    }

    @Test
    fun cancellingAParkedCollectorReleasesTheValueDepositedInTheRace() = runBlocking {
        val lifetime = Lifetime()
        val made = Made()
        val results = lifetime.admit(null) { Results(it, lifetime, made, null) }
        val queued = ArrayList<Runnable>()
        val paused = object : CoroutineDispatcher() {
            override fun dispatch(context: CoroutineContext, block: Runnable) {
                queued.add(block)
            }
        }
        val parked = launch(paused, CoroutineStart.UNDISPATCHED) {
            try {
                results.next()
            } finally {
                results.drop()
            }
        }
        results.onUpdate("\"a\"")
        parked.cancel()
        while (queued.isNotEmpty()) queued.removeAt(0).run()
        assertEquals(true, parked.isCancelled)
        assertEquals(true, made.gone())
        assertEquals(null, results.next())
    }

    /// docs/spec/runtime/kotlin.yaml, Subscribed, Closed
    private class Made : DeserializationStrategy<StringBuilder> {
        private var last: WeakReference<StringBuilder>? = null

        override val descriptor = String.serializer().descriptor

        override fun deserialize(decoder: Decoder): StringBuilder =
            StringBuilder(decoder.decodeString()).also { last = WeakReference(it) }

        fun gone(): Boolean {
            Runtime.getRuntime().gc()
            System.runFinalization()
            return last?.get() == null
        }
    }

    /// docs/spec/runtime/kotlin.yaml, Subscribed
    private fun held(lifetime: Lifetime): Results<List<String>> {
        val results = lifetime.admit(null) { Results(it, lifetime, ListSerializer(String.serializer()), null) }
        results.onUpdate("[\"a\"]")
        return results
    }

    /// docs/spec/mutations/settlement.yaml, Logged
    @Test
    fun aLogLineCarriesAMessageOnlyInADebuggableApp() {
        fun settled(outcome: Outcome, cause: Cause? = null) = TickEvent.Settlement(
            Settlement("m1", "pages:add", outcome, emptyList(), 0.0, 1, code = "EMBEDDED_REJECTED", cause = cause),
        )
        val events = listOf(
            settled(Outcome.Applied),
            settled(Outcome.Rejected, Cause(message = "The page is locked", code = "PAGE_LOCKED")),
            TickEvent.PushError("socket closed"),
            settled(Outcome.Rejected),
        )
        val failure = Failure(message = "The page is locked", code = "PAGE_LOCKED")
        val debuggable = Lines(debuggable = true)
        val release = Lines(debuggable = false)

        assertEquals(
            listOf(
                "[CONVEX M(pages:add)] PAGE_LOCKED: The page is locked (mutation m1)",
                "[CONVEX M(pages:add)] EMBEDDED_REJECTED: EMBEDDED_REJECTED (mutation m1)",
            ),
            events.mapNotNull(debuggable::refused),
        )
        assertEquals(
            listOf(
                "[CONVEX M(pages:add)] PAGE_LOCKED (mutation m1)",
                "[CONVEX M(pages:add)] EMBEDDED_REJECTED (mutation m1)",
            ),
            events.mapNotNull(release::refused),
        )
        assertEquals("store.reopen: PAGE_LOCKED The page is locked", debuggable.failed("store.reopen", failure))
        assertEquals("store.reopen: PAGE_LOCKED", release.failed("store.reopen", failure))
        assertEquals("replication.ended: PAGE_LOCKED The page is locked", debuggable.ended(failure))
        assertEquals("replication.ended: PAGE_LOCKED", release.ended(failure))

        val thrown = ClientException.ConvexException(embeddedData("EMBEDDED_CLOSED", "The page is locked"))
        val shipped = object : ContextWrapper(context) {
            override fun getApplicationInfo() = ApplicationInfo()
        }
        assertEquals("sign-in: EMBEDDED_CLOSED", release.caught("sign-in", thrown))
        assertEquals("sign-in: IllegalStateException", release.caught("sign-in", IllegalStateException("The page is locked")))
        assertSame(thrown, Lines(context).whole(thrown))
        assertNull(Lines(shipped).whole(thrown))
        assertNull(Lines(null).whole(thrown))
    }

    private fun rows(body: suspend CoroutineScope.() -> Unit) = runBlocking {
        body()
        coroutineContext.cancelChildren()
    }

    private fun CoroutineScope.client(observer: ConnectionStateSubscriber?): MobileConvexClient {
        val path = File(context.cacheDir, "${UUID.randomUUID()}/embedded.store").path
        val client = MobileConvexClient("", "kotlin-bench", observer, EmbeddedStore.open(context, path, "unbundled"))
        launch(Dispatchers.Main.immediate, CoroutineStart.UNDISPATCHED) { client.transitions().collect { heard.add("transition") } }
        return client
    }

    private suspend fun collect(client: MobileConvexClient, failed: CompletableDeferred<Unit>?) {
        subscription(client, "notes:list", null, ListSerializer(String.serializer()))
            .catch {
                heard.add("failure")
                failed?.complete(Unit)
            }
            .collect { heard.add("value") }
    }

    private suspend fun CoroutineScope.failure(client: MobileConvexClient) {
        val failed = CompletableDeferred<Unit>()
        launch(Dispatchers.Main.immediate) { collect(client, failed) }
        failed.await()
        barrier()
    }

    /// docs/spec/runtime/kotlin.yaml, Main
    private suspend fun barrier() = suspendCancellableCoroutine<Unit> { done -> main.post { done.resume(Unit) } }

    /// docs/spec/runtime/kotlin.yaml, Main
    private inner class Gate(
        private val enqueues: Int = 1,
        private val opening: () -> Unit = {},
        private val held: CountDownLatch? = null,
    ) : CoroutineDispatcher(), ConnectionStateSubscriber {
        private val executor = Executors.newSingleThreadExecutor { Thread(it).apply { isDaemon = true } }
        private val queued = CountDownLatch(enqueues)
        private val released = CountDownLatch(1)
        @Volatile private var reported = false
        private var resumed = 0

        override fun dispatch(context: CoroutineContext, block: Runnable) {
            executor.execute {
                val enqueuing = reported && resumed < enqueues
                if (enqueuing) {
                    resumed += 1
                    held?.await()
                }
                block.run()
                if (enqueuing) queued.countDown()
            }
        }

        suspend fun then(action: suspend () -> Unit) {
            withContext(Dispatchers.IO) { queued.await() }
            action()
            released.countDown()
        }

        override fun onLocalChange(state: LocalState) {
            when (state) {
                LocalState.Unopened -> opening()
                is LocalState.Failed -> {
                    reported = true
                    main.post { released.await() }
                }
                LocalState.Idle, is LocalState.Ready, LocalState.Closed -> Unit
            }
        }

        override fun onStateChange(state: WebSocketState) {}

        override fun onConnectionStateChange(state: ConnectionState) {}

        override fun onProtocolChange(state: ProtocolState) {}

        override fun onFailureChange(failure: ConvexError?) {}

        override fun onPausedChange(paused: Paused?) {}
    }
}
