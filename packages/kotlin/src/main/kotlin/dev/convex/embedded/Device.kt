package dev.convex.embedded

import dev.convex.android.SpanExporter
import dev.convex.embedded.host.Native
import dev.convex.embedded.host.closed
import dev.convex.embedded.host.mapped
import dev.convex.embedded.host.opened
import dev.convex.embedded.host.Performer
import dev.convex.embedded.host.Settle
import dev.convex.embedded.wire.CallKind
import dev.convex.embedded.wire.CallRequest
import dev.convex.embedded.wire.Contract
import dev.convex.embedded.wire.CoreAnswer
import dev.convex.embedded.wire.CoreEffect
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.Failure
import dev.convex.embedded.wire.HostFailure
import dev.convex.embedded.wire.HostFailureKind
import dev.convex.embedded.wire.Reply
import dev.convex.embedded.wire.RemoteOptions
import dev.convex.embedded.wire.Stand
import dev.convex.embedded.wire.Status
import dev.convex.embedded.wire.Transport
import dev.convex.embedded.wire.Writer
import dev.convex.embedded.wire.readEffect
import dev.convex.embedded.wire.writeInput
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.util.Log
import dev.convex.android.EmbeddedStore
import dev.convex.android.PeerRefusal
import dev.convex.android.PeerRoom
import dev.convex.android.Publication
import dev.convex.android.SessionState
import java.io.FileNotFoundException
import java.nio.ByteBuffer
import java.security.SecureRandom
import java.util.concurrent.Executors
import kotlin.coroutines.EmptyCoroutineContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.completeWith
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/** What the core, or the code around it, refused, as the typed record the core reports. */
internal class StoreFailure(val failure: Failure) : Exception(failure.message) {
  constructor(message: String) : this(Failure(message = message))

  companion object {
    /** The failure of a native call that answered no record: the JSON text of its code, refusal and message. */
    fun bridge(text: String): StoreFailure {
      val parsed = try {
        Json.parseToJsonElement(text) as? JsonObject
      } catch (_: Exception) {
        null
      }
      val field = { name: String -> (parsed?.get(name) as? JsonPrimitive)?.takeIf { it.isString }?.content }
      return StoreFailure(Failure(message = field("message") ?: text, code = field("code"), refusal = field("refusal")))
    }
  }
}

/** The deployment a device replicates with, when it has one. */
internal class Deployment(val url: String, val clientId: String)

/**
 * One subscriber of a watch the core shares among every subscription of its query: each answer
 * the core releases to it, whole or as edits, as Convex's SDK hands it on; neither while it loads.
 */
internal interface Follower {
  /**
   * Reads [answer] or [edits] on the host's thread and returns what hands it to the subscriber,
   * run on the main thread with the rest of its turn's answers; `null` hands nothing. [unheld]
   * tells the core it holds no answer to land edits over (docs/spec/queries/watches.yaml, Unheld).
   */
  fun publish(publication: Publication, unheld: () -> Unit): (() -> Unit)?
}

/**
 * A store opened on this device: its core, which runs on a thread the library owns and hands this
 * class each turn's effects, and the one serial thread of this class's host code, which performs
 * them and takes every event that reaches it (sockets, transfers, the application's calls). Every
 * input reaches the core from that thread, and no state of the class is written from another;
 * [state] alone is read elsewhere, as one whole value.
 */
internal class Device private constructor(
  val deployment: Deployment?,
  /**
   * The landing of the last turn whose block the main thread ran, which a mutation names
   * (docs/spec/fields/base.yaml, Device); the client's, shared with it.
   */
  private val handed: Handed,
  private val context: Context,
  /** docs/spec/sync/status.yaml, Exported */
  private val spans: Spans?,
) : Transport {
  private var key: String? = null
  private var cache: String? = null
  private var slot: Slot? = null

  private val executor = Executors.newSingleThreadExecutor { Thread(it, "convex-embedded-host") }
  val host = executor.asCoroutineDispatcher()
  val scope = CoroutineScope(SupervisorJob() + host)

  private val answers = HashMap<Long, CompletableDeferred<CoreAnswer>>()
  private val writes = HashSet<Long>()
  private var edges: Pair<Context, ComponentCallbacks2>? = null
  private val watches = HashMap<Long, Follower>()
  /** The landing the core's last `landed` effect named, on this class's thread. */
  private var stamp: Long? = null

  /**
   * Where the host stands, written on its thread alone: [State.Asked] waits on the store's open,
   * and [State.Fenced] holds the close under way, whose `done` a second close awaits. A failure
   * keeps the handle, null when the open had not answered yet, for close to free
   * (docs/spec/storage/close.md, Settled, Drained).
   */
  @Volatile
  var state: State = State.Asked
    private set

  // docs/spec/storage/lifecycle.yaml, Host
  sealed interface State {
    data object Asked : State

    data class Open(val handle: Long) : State

    data class Ended(val handle: Long?, val error: StoreFailure) : State

    data class Fenced(val done: CompletableDeferred<Unit>) : State

    data class Closed(val outcome: Result<Unit>) : State
  }

  /** The native host's number while it holds a store, else 0, which the native side refuses. */
  val handle: Long
    get() = when (val now = state) {
      is State.Open -> now.handle
      is State.Ended -> now.handle ?: 0L
      is State.Asked, is State.Fenced, is State.Closed -> 0L
    }

  /** What a call made once the store stopped taking inputs fails with, read off the state. */
  private val refusal: StoreFailure
    get() = (state as? State.Ended)?.error ?: StoreFailure(ENDED)

  val sockets = Sockets(this)
  val transfers = Transfers(this)
  val identity = Identity(this)
  /** Where replication stands, as the core last reported it. */
  private var status: Status? = null
  /** Where the store's session stands, as the core's `shared` effect last named it. */
  val shared = MutableStateFlow<SessionState>(SessionState.Closed)
  /**
   * The rooms of the core's `peers` report, null until it first sent one; the core sends it only
   * while a reader observes it (docs/spec/sync/peers.yaml, Observed).
   */
  val rooms = MutableStateFlow<List<PeerRoom>?>(null)
  /** How many readers observe the rooms. */
  private var observers = 0
  /** The local network's DNS-SD while the loop's endpoint is open (docs/spec/sync/peers.yaml, Advertised). */
  private var nearby: Nearby? = null
  private val reports = object : Reports {
    override val executor = this@Device.executor

    override fun post(work: () -> Unit) {
      scope.launch { work() }
    }

    override fun found(key: ByteArray, addresses: ByteArray) {
      give(CoreInput.Found(key, addresses))
    }

    override fun browsed() {
      give(CoreInput.Browsed)
    }
  }

  /**
   * Where replication stands, each time the core reports it moved; one set on the core's thread
   * hears the last report first, so none made before it is lost.
   */
  var onStatus: ((Status) -> Unit)? = null
    set(value) {
      field = value
      status?.let { value?.invoke(it) }
    }

  /** Posts one encoded call to the core's thread; the reply settles on that thread. */
  override suspend fun call(request: ByteArray): ByteArray =
    suspendCancellableCoroutine { continuation ->
      val buffer = ByteBuffer.allocateDirect(request.size)
      buffer.put(request)
      buffer.flip()
      try {
        Native.post(
          handle,
          buffer,
          request.size,
          Settle { reply ->
            val bytes = ByteArray(reply.remaining())
            reply.get(bytes)
            continuation.resume(bytes)
          },
        )
      } catch (error: IllegalStateException) {
        continuation.resumeWithException(StoreFailure(error.message ?: "the store failed"))
      }
    }

  /** The one direct buffer lent to the core, which reads it before `give` returns. */
  private var inputs = ByteBuffer.allocateDirect(256)

  /**
   * One reader of the rooms begins, or ends, observing them, from any thread: the core is told,
   * on the host's thread, when they gain their first reader and lose their last.
   */
  fun report(on: Boolean) {
    scope.launch {
      val was = observers > 0
      observers = maxOf(0, observers + if (on) 1 else -1)
      if (was != observers > 0) give(CoreInput.Observe(observers > 0, false, spans != null))
    }
  }

  /**
   * On the host's thread: queues `input` for the core's next turn; the number the core gave a call
   * or watch it opens, 0 once the store stopped taking inputs.
   */
  fun give(input: CoreInput): Long {
    val open = state as? State.Open ?: return 0L
    val out = Writer()
    writeInput(out, input)
    val bytes = out.finish()
    if (inputs.capacity() < bytes.size) inputs = ByteBuffer.allocateDirect(maxOf(bytes.size, inputs.capacity() * 2))
    inputs.clear()
    inputs.put(bytes)
    try {
      return Native.give(open.handle, inputs, bytes.size)
    } catch (error: IllegalStateException) {
      fail(StoreFailure.bridge(error.message ?: "the store failed"))
      return 0L
    } finally {
      if (input is CoreInput.Slotted && input.secret != null) {
        out.wipe()
        bytes.fill(0)
        for (at in bytes.indices) inputs.put(at, 0)
      }
    }
  }

  /** Where the core's thread hands each turn's effects: performed in order on this class's thread. */
  private val performer = Performer { turn ->
    val reply = ByteArray(turn.remaining())
    turn.get(reply)
    scope.launch {
      try {
        val turn = Turn()
        val stood = stamp
        val effects = effects(reply)
        if (effects.any { it is CoreEffect.Fill }) reply.fill(0)
        for (effect in effects) perform(effect, turn)
        land(turn, stamp.takeIf { it != stood })
        for (settle in turn.settled) settle()
      } catch (error: Exception) {
        fail(error)
      }
    }
  }

  /** The answer to the call `build` makes under the number the core gives it. */
  suspend fun ask(build: (Long) -> CoreInput): CoreAnswer {
    val (call, answered) = withContext(host) { open(build) }
    try {
      return answered.await()
    } finally {
      withContext(NonCancellable + host) { settled(call) }
    }
  }

  /** Whether the call's caller is gone: a call not yet granted never runs. */
  fun abandon(call: Long) {
    give(CoreInput.Abandon(call))
  }

  /** Makes a call and returns the number the core gave it with the answer it will settle. */
  fun open(build: (Long) -> CoreInput): Pair<Long, CompletableDeferred<CoreAnswer>> {
    val answered = CompletableDeferred<CoreAnswer>()
    val input = build(0L)
    val call = give(input)
    if (state !is State.Open) {
      if (input is CoreInput.Call && input.request.kind == CallKind.Mutation) handed.unmake()
      answered.completeExceptionally(refusal)
    } else {
      answers[call] = answered
      if (input is CoreInput.Commit || (input is CoreInput.Call && input.request.kind == CallKind.Mutation)) writes.add(call)
    }
    return call to answered
  }

  fun settled(call: Long) {
    answers.remove(call)
    writes.remove(call)
  }

  /** Opens the watch `build` makes under the number the core gives it, its answers published to `handler`. */
  fun watch(handler: Follower, build: (Long) -> CoreInput): Long {
    val watch = give(build(0L))
    if (state is State.Open) {
      watches[watch] = handler
    } else {
      handler.publish(Publication(CoreAnswer.Failed(refusal.failure), null, null)) {}?.let { hand -> main { hand() } }
    }
    return watch
  }

  fun unwatch(watch: Long) {
    watches.remove(watch)
    give(CoreInput.Unwatch(watch))
  }

  /**
   * A call's request: its name, its arguments' encoding, what the store must stand as, and for a
   * mutation the landing [landed] its client was handed when it made it.
   */
  fun request(kind: CallKind, name: String, args: ByteArray, landed: Long?): CallRequest =
    CallRequest(
      kind = kind,
      name = name,
      args = args,
      stand = identity.stand,
      landed = if (kind == CallKind.Mutation) landed else null,
    )

  /** The effects a turn released, behind the byte that says whether more is owed and the instant the core next wakes at. */
  private fun effects(reply: ByteArray): List<CoreEffect> {
    return Reply.read(reply) { input ->
      input.bool()
      if (input.bool()) input.f64()
      val out = ArrayList<CoreEffect>()
      while (!input.done) out.add(readEffect(input))
      out
    }
  }

  /**
   * Hands a turn's answers to their subscribers in one block on the main thread, so every watch
   * holds its answer before any later main-thread work reads one (docs/spec/queries/watches.yaml,
   * Transition), unless a mutation the client made is still untaken (Taken): [handed] holds it
   * then. A block still queued once the store stopped taking inputs hands nothing. The landing the turn stood at,
   * [stood] when it moved, is the one its calls name once the block handed it. Its settlements are
   * told once it is queued, so a caller resumed on the main thread runs after it, and a main
   * thread blocked on one is not needed to settle it (docs/spec/fields/base.yaml, Device).
   */
  private fun land(turn: Turn, stood: Long?) {
    if (turn.landing.isEmpty() && stood == null && turn.took == 0) return
    val at = stamp
    main {
      if (state is State.Open) {
        for (hand in handed.land(at, turn.landing, turn.took)) hand()
      }
    }
  }

  /**
   * Queues [block] where a coroutine resumed on `Dispatchers.Main` is queued: the main looper
   * passes those asynchronous messages ahead of a plain post while a frame's barrier stands, so a
   * plain post could run after the main-thread work a later settlement resumes.
   */
  private fun main(block: () -> Unit) {
    Dispatchers.Main.dispatch(EmptyCoroutineContext, Runnable { block() })
  }

  /** Performs one effect of [turn]: a settlement is told once the turn's block is queued. */
  private fun perform(effect: CoreEffect, turn: Turn) {
    when (effect) {
      is CoreEffect.Settle -> {
        val answered = answers.remove(effect.call) ?: return
        writes.remove(effect.call)
        val answer = effect.answer
        val settle = {
          if (answer is CoreAnswer.Failed) {
            answered.completeExceptionally(StoreFailure(answer.failure))
          } else {
            answered.complete(answer)
          }
        }
        turn.settled.add { settle() }
      }
      is CoreEffect.Connect, is CoreEffect.Send, is CoreEffect.Cancel, is CoreEffect.Close, is CoreEffect.Auth,
      is CoreEffect.Upload, is CoreEffect.Download, is CoreEffect.Fetch, is CoreEffect.Slot, is CoreEffect.Fill,
      is CoreEffect.Empty, is CoreEffect.Mark, is CoreEffect.Browse, is CoreEffect.Advertise ->
        if (state is State.Open) platform(effect) else if (effect is CoreEffect.Fill) effect.secret.fill(0)
      is CoreEffect.Taken -> Unit
      is CoreEffect.Identity -> Unit
      is CoreEffect.Holder -> Unit
      is CoreEffect.Attend -> Unit
      is CoreEffect.Deposed -> Unit
      is CoreEffect.Moved -> Unit
      is CoreEffect.Trace -> Log.e("ConvexEmbedded", "${effect.span}: ${effect.error}")
      is CoreEffect.Span -> spans?.span(effect.span)
      is CoreEffect.Log -> Unit
      is CoreEffect.Tick -> Unit
      is CoreEffect.Migrated -> Unit
      is CoreEffect.Status -> {
        status = effect.status
        onStatus?.invoke(effect.status)
      }
      is CoreEffect.Publish ->
        Publication(effect.answer, effect.edits, effect.puts).let { publication ->
          effect.subscribers.forEach { subscriber ->
            watches[subscriber]
              ?.publish(publication) { give(CoreInput.Unheld(subscriber)) }
              ?.let { hand ->
                // docs/spec/queries/watches.yaml, Urls
                val shown = effect.owed?.let { owed -> { scope.launch { give(CoreInput.Shown(subscriber, owed)) }; Unit } }
                turn.landing.add(Hand(subscriber, hand, shown))
              }
          }
        }
      is CoreEffect.Urls -> Unit
      is CoreEffect.Ended -> Log.e("ConvexEmbedded", effect.failure.message)
      is CoreEffect.Landed -> stamp = effect.at
      is CoreEffect.Took -> turn.took += effect.writes.toInt()
      is CoreEffect.Keyed -> Unit
      is CoreEffect.Share -> share(effect.link)
      is CoreEffect.Listen -> Unit
      is CoreEffect.Unlisten -> {
        nearby?.close()
        nearby = null
      }
      is CoreEffect.Dial -> Unit
      is CoreEffect.Transmit -> Unit
      is CoreEffect.Channel -> Unit
      is CoreEffect.Unlink -> Unit
      is CoreEffect.Peers -> rooms.value = effect.report.rooms.map(::PeerRoom)
      is CoreEffect.Keys -> Unit
      is CoreEffect.Shared ->
        shared.value =
          if (effect.open) SessionState.Open(effect.links.toInt(), PeerRefusal.decode(effect.refused)) else SessionState.Closed
    }
  }

  /** Performs an effect that reaches the platform, which only an open store asks for. */
  private fun platform(effect: CoreEffect) {
    when (effect) {
      is CoreEffect.Connect -> {
        mark("connect")
        sockets.connect(effect.socket, effect.url, effect.convexClientHeader)
      }
      is CoreEffect.Send -> sockets.send(effect.socket, effect.message)
      is CoreEffect.Cancel -> transfers.cancel(effect.op)
      is CoreEffect.Close -> sockets.close(effect.socket)
      is CoreEffect.Auth -> identity.token(effect.op, effect.forceRefreshToken)
      is CoreEffect.Upload -> transfers.upload(effect.op, effect.upload)
      is CoreEffect.Download -> transfers.download(effect.op, effect.url, effect.chunk)
      is CoreEffect.Fetch -> transfers.fetch(effect.op, effect.request)
      is CoreEffect.Slot -> slotted(effect.op, effect.name, effect.synced, effect.count)
      is CoreEffect.Fill -> filled(effect.op, effect.name, effect.secret, effect.synced, effect.count)
      is CoreEffect.Empty -> emptied(effect.op, effect.name, effect.synced)
      is CoreEffect.Mark -> marked(effect.op, effect.name, effect.count)
      is CoreEffect.Browse -> nearby?.browse(effect.add, effect.drop)
      is CoreEffect.Advertise -> {
        nearby?.close()
        nearby = Nearby(reports, context, effect.key, effect.port.toInt())
      }
      else -> Unit
    }
  }

  /**
   * Presents the platform's share sheet carrying the invite link [link] (docs/spec/sync/keys.yaml,
   * Invited); one the system refuses to start is logged, never the link, which is a secret as the
   * codes are.
   */
  private fun share(link: String) {
    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link)
    try {
      context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (error: RuntimeException) {
      Log.e("ConvexEmbedded", "keys.share: ${error.javaClass.simpleName}")
    }
  }

  /** Reads the secret slot [name] off the core's thread, answered `slotted` (docs/spec/sync/keys.yaml, Slot). */
  private fun slotted(op: Long, name: String, synced: Boolean, count: Long?) {
    val slot = slot ?: return
    val held = if (synced) Synced(context, slot) else null
    scope.launch(Dispatchers.IO) {
      val input = try {
        val secret = when {
          held != null -> held.read(name)
          count != null -> slot.device(name, count)
          else -> slot.read(name)
        }
        CoreInput.Slotted(op, secret = secret)
      } catch (error: Exception) {
        CoreInput.Slotted(op, failure = HostFailure(HostFailureKind.Refused, error.message ?: error.javaClass.simpleName))
      }
      try {
        withContext(host) { give(input) }
      } finally {
        input.secret?.fill(0)
      }
    }
  }

  /** Writes [secret] to the empty slot [name] off the core's thread, answered `filled`. */
  private fun filled(op: Long, name: String, secret: ByteArray, synced: Boolean, count: Long?) {
    val slot = slot ?: return
    val held = if (synced) Synced(context, slot) else null
    scope.launch(Dispatchers.IO) {
      val input = try {
        if (held != null) held.fill(name, secret) else slot.fill(name, secret, count)
        CoreInput.Filled(op)
      } catch (error: Exception) {
        CoreInput.Filled(op, failure = HostFailure(HostFailureKind.Refused, error.message ?: error.javaClass.simpleName))
      } finally {
        secret.fill(0)
      }
      withContext(host) { give(input) }
    }
  }

  /** Removes the slot [name] off the core's thread, answered `emptied`. */
  private fun emptied(op: Long, name: String, synced: Boolean) {
    val slot = slot ?: return
    val held = if (synced) Synced(context, slot) else null
    scope.launch(Dispatchers.IO) {
      val input = try {
        if (held != null) held.empty(name) else slot.empty(name)
        CoreInput.Emptied(op)
      } catch (error: Exception) {
        CoreInput.Emptied(op, failure = HostFailure(HostFailureKind.Refused, error.message ?: error.javaClass.simpleName))
      }
      withContext(host) { give(input) }
    }
  }

  /** docs/spec/storage/durability.md, Marker */
  private fun marked(op: Long, name: String, count: Long) {
    val slot = slot ?: return
    scope.launch(Dispatchers.IO) {
      val input = try {
        slot.mark(name, count)
        CoreInput.Marked(op)
      } catch (error: Exception) {
        CoreInput.Marked(op, failure = HostFailure(HostFailureKind.Refused, error.message ?: error.javaClass.simpleName))
      }
      withContext(host) { give(input) }
    }
  }

  /**
   * The core or this host failed: everything waiting on the core is refused with `error`, typed,
   * and a write `EMBEDDED_COMMIT_INDETERMINATE` (docs/spec/storage/end.md, Unknown).
   */
  fun fail(error: Throwable) {
    val handle = when (val now = state) {
      is State.Asked -> null
      is State.Open -> now.handle
      is State.Ended, is State.Fenced, is State.Closed -> return
    }
    val ended = error as? StoreFailure
      ?: StoreFailure(Failure(code = "EMBEDDED_RUNTIME", message = "embedded store ended: $error"))
    val unknown = StoreFailure(Failure(code = "EMBEDDED_COMMIT_INDETERMINATE", message = ended.failure.message))
    state = State.Ended(handle, ended)
    handed.clear()
    for ((call, answered) in answers) answered.completeExceptionally(if (call in writes) unknown else ended)
    answers.clear()
    writes.clear()
  }

  /** Fences the store each time the application's UI is hidden, the process's `ON_STOP`. */
  private fun observe(context: Context) {
    val callbacks = object : ComponentCallbacks2 {
      override fun onTrimMemory(level: Int) {
        if (level == ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN) {
          scope.launch { runCatching { flush() } }
        }
      }

      override fun onConfigurationChanged(newConfig: Configuration) = Unit

      @Deprecated("Deprecated in Java")
      override fun onLowMemory() = Unit
    }
    context.registerComponentCallbacks(callbacks)
    edges = context to callbacks
  }

  suspend fun flush() {
    ask { CoreInput.Flush(it) }
  }

  suspend fun clear() {
    ask { CoreInput.Reset(it) }
  }

  /**
   * Closes the store once every write is durable and releases everything the host holds, a failed
   * store's handle included. The core settles the calls in flight before its close completes;
   * whatever is still waiting after it is refused `EMBEDDED_CLOSED`. Throws the failure of the
   * store's last sync, after releasing everything; a second close awaits the first and answers as
   * it did (docs/spec/storage/close.md, Settled).
   */
  suspend fun close() {
    fenced().await()
  }

  /**
   * The close under way, begun on the host's thread unless one already was. A device that closed
   * has shut that thread, so a close that finds it shut reads the outcome off the state.
   */
  private suspend fun fenced(): Deferred<Unit> =
    awaited(state)
      ?: try {
        withContext(host) { awaited(state) ?: fence() }
      } catch (error: CancellationException) {
        currentCoroutineContext().ensureActive()
        awaited(state) ?: throw error
      }

  /** The close [now] already holds, under way or done; null when none began. */
  private fun awaited(now: State): Deferred<Unit>? =
    when (now) {
      is State.Fenced -> now.done
      is State.Closed -> CompletableDeferred<Unit>().apply { completeWith(now.outcome) }
      is State.Asked, is State.Open, is State.Ended -> null
    }

  /**
   * On the host's thread: fences the store and frees it. The sockets go before the core closes,
   * so no frame reaches a closing core.
   */
  private fun fence(): Deferred<Unit> {
    val handle = when (val now = state) {
      is State.Open -> now.handle
      is State.Ended -> now.handle
      is State.Asked, is State.Fenced, is State.Closed -> null
    }
    val done = CompletableDeferred<Unit>()
    state = State.Fenced(done)
    handed.clear()
    edges?.let { (context, callbacks) -> context.unregisterComponentCallbacks(callbacks) }
    edges = null
    transfers.abort()
    sockets.closeAll()
    nearby?.close()
    nearby = null
    scope.launch {
      val outcome = runCatching { if (handle != null) Native.closed(handle) else Unit }
      for (answered in answers.values) answered.completeExceptionally(StoreFailure(ENDED))
      answers.clear()
      writes.clear()
      state = State.Closed(outcome)
      done.completeWith(outcome)
      release()
    }
    return done
  }

  /** On the host's thread: the store opened as [handle], which a device that failed meanwhile keeps for close to free. */
  private fun opened(handle: Long) {
    state = (state as? State.Ended)?.copy(handle = handle) ?: State.Open(handle)
  }

  private fun release() {
    scope.cancel()
    executor.shutdown()
  }

  private suspend fun start(app: EmbeddedApp) {
    // Given in one turn, in this order and unawaited: the core holds the dial until the install lands.
    val calls = withContext(host) {
      if (spans != null) give(CoreInput.Observe(peers = false, keys = false, spans = true))
      val install = open { CoreInput.Install(it, app.root, emptyList(), key = key, cache = cache) }
      val arrive = open { CoreInput.Arrive(it, hosted = deployment != null) }
      give(CoreInput.Jobs(local = deployment != null))
      listOfNotNull(
        install,
        arrive,
        deployment?.let { deployment ->
          open {
            CoreInput.Start(
              it,
              RemoteOptions(
                url = deployment.url,
                schemaHash = app.schemaHash,
                moduleGraphHash = app.moduleGraphHash,
                contractId = Contract.WIRE,
                label = "${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}",
                convexClientHeader = deployment.clientId,
              ),
            )
          }
        },
      )
    }
    val answers = calls.mapIndexed { index, (call, answered) ->
      try {
        runCatching { answered.await() }.also { if (index == 0) mark("installed") }
      } finally {
        withContext(NonCancellable + host) { settled(call) }
      }
    }
    answers[0].getOrThrow()
    identity.arrived(answers[1].getOrThrow())
    answers.getOrNull(2)?.onFailure {
      if (it is StoreFailure) Log.e("ConvexEmbedded", it.failure.message) else throw it
    }
  }

  companion object {
    /**
     * The key of the store at `path`, read from its slot before the open reads any byte
     * (docs/spec/storage/cipher.md, Key): a slot that reads empty is filled with a key drawn for it
     * before the store opens, and one that cannot be read refuses the open, writing nothing.
     */
    private fun key(slot: Slot, path: String): ByteArray {
      val name = Native.storeSlot(path)
      val held = try {
        slot.read(name)
      } catch (error: Slot.Refused) {
        throw StoreFailure(Failure(message = error.message ?: error.code, code = error.code))
      }
      held?.let { return it }
      val drawn = ByteArray(32).also { SecureRandom().nextBytes(it) }
      try {
        slot.fill(name, drawn)
      } catch (error: Exception) {
        drawn.fill(0)
        throw StoreFailure(Failure(message = "the store's slot could not be filled: ${error.message}", code = Slot.STORAGE))
      }
      return drawn
    }

    /**
     * Opens the store `store` names and installs the application's functions in its core, its pack
     * read while the store opens.
     */
    suspend fun open(
      store: EmbeddedStore,
      deployment: Deployment?,
      handed: Handed,
      exporter: SpanExporter?,
    ): Device = coroutineScope {
      mark("open")
      try {
        Native.admit(Contract.BRIDGE, Contract.WIRE, Contract.STORAGE)
      } catch (error: IllegalStateException) {
        throw StoreFailure.bridge(error.message ?: "the native library was not admitted")
      }
      // Held as a result, so a failed reading leaves the open it runs beside to finish and be closed.
      val placing = async { runCatching { Native.mapped(store.root) }.also { mark("mapped") } }
      val dialed = deployment?.let { Native.dial(it.url, it.clientId) }?.split('\u0000', limit = 2)
      val device = Device(deployment, handed, store.application, exporter?.let(::Spans))
      if (dialed != null) device.scope.launch { device.sockets.prime(dialed[0], dialed[1]) }
      device.cache = store.cache
      val slot = Slot(store.path, device.context.noBackupFilesDir)
      device.slot = slot
      try {
        val key = withContext(Dispatchers.IO) { key(slot, store.path) }
        try {
          val handle = Native.opened(store.path, store.path, UNAUTHENTICATED, key, device.performer)
          withContext(device.host) { device.opened(handle) }
        } finally {
          key.fill(0)
        }
        mark("opened")
      } catch (error: Exception) {
        placing.cancel()
        withContext(NonCancellable + device.host) { device.sockets.closeAll() }
        device.release()
        throw error
      }
      try {
        val app = placing.await().getOrThrow()
        device.key =
          try {
            store.assets.open(store.key).use { String(it.readBytes()) }
          } catch (_: FileNotFoundException) {
            null
          }
        device.start(app)
      } catch (error: Exception) {
        device.close()
        throw error
      }
      withContext(device.host) { device.observe(store.application) }
      device
    }

    internal fun mark(name: String) {
      if (Log.isLoggable(TAG, Log.DEBUG)) Log.d(TAG, "launch $name")
    }

    private const val TAG = "ConvexEmbedded"
    private const val UNAUTHENTICATED = "unauthenticated"
    private val ENDED = Failure(code = "EMBEDDED_CLOSED", message = "method called after shutdown began")
  }
}

/** What one turn released: its answers, and the settlements told once its block is queued. */
private class Turn {
  val landing = ArrayList<Hand>()
  val settled = ArrayList<() -> Unit>()
  var took = 0
}

/** docs/spec/queries/watches.yaml, Urls */
internal class Hand(val subscriber: Long, val hand: () -> Unit, val shown: (() -> Unit)?)

/**
 * The landing a client was last handed, and the mutations it made that no turn is known to have
 * taken, behind which the main thread holds every turn's answers (docs/spec/queries/watches.yaml,
 * Taken): landed on the main thread, counted where a call is made.
 */
internal class Handed {
  private var at: Long? = null
  private var untaken = 0
  private var behind = ArrayList<Hand>()
  private var stood: Long? = null

  /** A mutation is made: the landing it names; its turns' answers are held until one takes it. */
  @Synchronized
  fun make(): Long? {
    untaken += 1
    return at
  }

  /** A mutation made never reached the core: what it held lands on the main thread. */
  fun unmake() {
    val held = synchronized(this) {
      untaken -= 1
      untaken == 0 && behind.isNotEmpty()
    }
    if (held) Dispatchers.Main.dispatch(EmptyCoroutineContext, Runnable { for (hand in release()) hand() })
  }

  /**
   * On the main thread: a turn standing at [landed] that took [took] mutations released [hands].
   * What to hand now: every answer held and these, each subscriber's last alone, once no mutation
   * made is untaken; none before.
   */
  @Synchronized
  fun land(landed: Long?, hands: List<Hand>, took: Int): List<() -> Unit> {
    untaken -= took
    stood = landed
    behind.addAll(hands)
    return released()
  }

  @Synchronized
  private fun release(): List<() -> Unit> = released()

  private fun released(): List<() -> Unit> {
    if (untaken > 0) return emptyList()
    at = stood
    val last = HashMap<Long, Int>()
    behind.forEachIndexed { index, held -> last[held.subscriber] = index }
    val handing = behind.filterIndexed { index, held -> last[held.subscriber] == index }.map { it.hand }
    val shown = behind.mapNotNull { it.shown }
    behind = ArrayList()
    return handing + shown
  }

  /** The store closed: nothing it held is handed, and no mutation of it is waited on. */
  @Synchronized
  fun clear() {
    untaken = 0
    behind = ArrayList()
  }
}
