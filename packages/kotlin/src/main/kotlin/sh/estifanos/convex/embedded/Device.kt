package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.SpanExporter
import sh.estifanos.convex.embedded.host.Native
import sh.estifanos.convex.embedded.host.Settled
import sh.estifanos.convex.embedded.platform.Owner
import sh.estifanos.convex.embedded.platform.Platform
import sh.estifanos.convex.embedded.platform.Slot
import sh.estifanos.convex.embedded.host.Performer
import sh.estifanos.convex.embedded.host.Released
import sh.estifanos.convex.embedded.host.Settle
import sh.estifanos.convex.embedded.wire.CallKind
import sh.estifanos.convex.embedded.wire.CallRequest
import sh.estifanos.convex.embedded.wire.Contract
import sh.estifanos.convex.embedded.wire.CoreAnswer
import sh.estifanos.convex.embedded.wire.CoreEffect
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.Failure
import sh.estifanos.convex.embedded.wire.FileStoreInput
import sh.estifanos.convex.embedded.wire.Minted
import sh.estifanos.convex.embedded.wire.Outcome
import sh.estifanos.convex.embedded.wire.KeysReport
import sh.estifanos.convex.embedded.wire.RemoteOptions
import sh.estifanos.convex.embedded.wire.Reported
import sh.estifanos.convex.embedded.wire.Stand
import sh.estifanos.convex.embedded.wire.Status
import sh.estifanos.convex.embedded.wire.TickEvent
import sh.estifanos.convex.embedded.wire.Transport
import sh.estifanos.convex.embedded.wire.WireFailure
import sh.estifanos.convex.embedded.wire.Writer
import sh.estifanos.convex.embedded.wire.writeInput
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.res.Configuration
import android.os.Handler
import android.os.Looper
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import android.util.Log
import sh.estifanos.convex.embedded.EmbeddedStore
import sh.estifanos.convex.embedded.Optimism
import sh.estifanos.convex.embedded.PeersState
import sh.estifanos.convex.embedded.Publication
import java.io.FileNotFoundException
import java.net.URI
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
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/// docs/spec/runtime/kotlin.yaml, Thrown
internal class StoreFailure(val failure: Failure) : Exception(failure.message) {
  constructor(message: String) : this(Failure(message = message))

  companion object {
    /// docs/spec/runtime/kotlin.yaml, Thrown; docs/spec/runtime/calls.yaml, Coded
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

/// docs/spec/runtime/kotlin.yaml, Placed
internal class Deployment(val url: String, val clientId: String)

/// docs/spec/queries/watches.yaml, Fan, Shared, Transition
internal interface Follower {
  /// docs/spec/queries/watches.yaml, Shared, Unheld, Transition; docs/spec/runtime/kotlin.yaml, Main
  fun publish(publication: Publication, unheld: () -> Unit): (() -> (() -> Unit)?)?
}

/// docs/spec/runtime/kotlin.yaml, Serial
internal class Device private constructor(
  val deployment: Deployment?,
  /// docs/spec/fields/base.yaml, Device; docs/spec/queries/watches.yaml, Taken
  private val taken: Taken,
  private val context: Context,
  /** docs/spec/sync/status.yaml, Exported */
  private val spans: Spans?,
) : Transport, Owner {
  private val lines = Lines(context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0)
  private var key: String? = null
  private var cache: String? = null
  private var platform: Platform? = null

  override val executor = Executors.newSingleThreadExecutor { Thread(it, "embedded-device") }
  override val host = executor.asCoroutineDispatcher()
  override val scope = CoroutineScope(SupervisorJob() + host)

  private val answers = HashMap<Long, Awaited>()
  /// docs/spec/mutations/optimistic.yaml, Native; docs/spec/runtime/kotlin.yaml, Optimistic
  private val laid = HashMap<Long, Optimism.Update>()
  private var edges: Pair<Context, ComponentCallbacks2>? = null
  /// docs/spec/runtime/calls.yaml, Visible
  private var shown: DefaultLifecycleObserver? = null
  private val watches = HashMap<Long, Follower>()
  /// docs/spec/fields/base.yaml, Device; docs/spec/runtime/calls.yaml, Landed
  private var stamp: Long? = null

  /// docs/spec/runtime/kotlin.yaml, Serial, Closed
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

  /// docs/spec/runtime/kotlin.yaml, Jni
  override val handle: Long
    get() = when (val now = state) {
      is State.Open -> now.handle
      is State.Ended -> now.handle ?: 0L
      is State.Asked, is State.Fenced, is State.Closed -> 0L
    }

  /// docs/spec/runtime/kotlin.yaml, Closed
  private val refusal: StoreFailure
    get() = (state as? State.Ended)?.error ?: StoreFailure(ENDED)

  val identity = Identity(this)
  /// docs/spec/sync/status.yaml, Derived
  private var status: Status? = null
  /// docs/spec/sync/peers.yaml, Observed
  val peers = MutableStateFlow<PeersState?>(null)
  /** docs/spec/sync/peers.yaml, Observed */
  val keys = MutableStateFlow<KeysReport?>(null)
  private val observers = IntArray(Report.entries.size)
  /// docs/spec/runtime/kotlin.yaml, Socket
  var onStatus: ((Status) -> Unit)? = null
    set(value) {
      field = value
      status?.let { value?.invoke(it) }
    }
  /// docs/spec/runtime/client.yaml, Sides; docs/spec/runtime/kotlin.yaml, Closed
  var onEnded: ((StoreFailure) -> Unit)? = null
    set(value) {
      field = value
      (state as? State.Ended)?.let { value?.invoke(it.error) }
    }

  /// docs/spec/runtime/kotlin.yaml, Serial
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
        // docs/spec/errors/codes.yaml, Bridged
        if (continuation.isActive) {
          continuation.resumeWithException(StoreFailure.bridge(error.message ?: "the store failed"))
        }
      }
    }

  /// docs/spec/runtime/kotlin.yaml, Serial
  private var inputs = ByteBuffer.allocateDirect(256)

  /// docs/spec/runtime/calls.yaml, Observed; docs/spec/sync/peers.yaml, Observed
  fun report(report: Report, on: Boolean) {
    scope.launch {
      val was = observed(Report.Peers) to observed(Report.Keys)
      observers[report.ordinal] = maxOf(0, observers[report.ordinal] + if (on) 1 else -1)
      if (was != (observed(Report.Peers) to observed(Report.Keys))) {
        give(CoreInput.Observe(observed(Report.Peers), observed(Report.Keys), spans != null))
      }
    }
  }

  private fun observed(report: Report): Boolean = observers[report.ordinal] > 0

  /** docs/spec/sync/peers.yaml, Observed */
  enum class Report { Peers, Keys }

  /// docs/spec/runtime/kotlin.yaml, Serial
  override fun give(input: CoreInput): Long {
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

  /// docs/spec/runtime/kotlin.yaml, Serial
  private val performer = Performer { turn ->
    val reply = ByteArray(turn.remaining())
    turn.get(reply)
    scope.launch {
      try {
        val turn = Turn()
        val stood = stamp
        val effects = Platform.effects(reply)
        if (effects.any { it is CoreEffect.Fill }) reply.fill(0)
        for (effect in effects) perform(effect, turn)
        land(turn, stamp.takeIf { it != stood })
        for (settle in turn.hostSettled) settle()
      } catch (error: Exception) {
        fail(error)
      }
    }
  }

  /// docs/spec/runtime/kotlin.yaml, Serial
  suspend fun ask(build: (Long) -> CoreInput): CoreAnswer {
    val (call, answered) = withContext(host) { open(build = build) }
    try {
      return answered.await()
    } finally {
      withContext(NonCancellable + host) { settled(call) }
    }
  }

  /// docs/spec/runtime/calls.yaml, Call
  fun abandon(call: Long) {
    give(CoreInput.Abandon(call))
  }

  /// docs/spec/runtime/kotlin.yaml, Serial
  fun open(update: Optimism.Update? = null, build: (Long) -> CoreInput): Pair<Long, CompletableDeferred<CoreAnswer>> {
    val answered = CompletableDeferred<CoreAnswer>()
    val input = build(0L)
    val call = give(input)
    if (state !is State.Open) {
      if (input is CoreInput.Call && input.request.kind == CallKind.Mutation) taken.unmake()
      if (update != null) taken.turn(laid = listOf(Optimism.Settled(update, answered = false))) {}
      answered.completeExceptionally(refusal)
    } else {
      if (update != null) laid[call] = update
      answers[call] = Awaited(
        answered,
        when {
          input is CoreInput.Commit || (input is CoreInput.Call && input.request.kind == CallKind.Mutation) -> Asker.Write
          input is CoreInput.Call -> Asker.Read
          else -> Asker.Host
        },
      )
    }
    return call to answered
  }

  fun settled(call: Long) {
    answers.remove(call)
  }

  /// docs/spec/runtime/kotlin.yaml, Serial
  fun watch(handler: Follower, build: (Long) -> CoreInput): Long {
    val watch = give(build(0L))
    if (state is State.Open) {
      watches[watch] = handler
    } else {
      handler.publish(Publication(CoreAnswer.Failed(refusal.failure), null, null)) {}?.let { deposit ->
        taken.turn { deposit()?.let(taken::handed) }
      }
    }
    return watch
  }

  fun unwatch(watch: Long) {
    watches.remove(watch)
    give(CoreInput.Unwatch(watch))
  }

  /// docs/spec/runtime/calls.yaml, Request; docs/spec/fields/base.yaml, Device
  fun request(kind: CallKind, name: String, args: ByteArray, landed: Long?): CallRequest =
    CallRequest(
      kind = kind,
      name = name,
      args = args,
      stand = identity.stand,
      landed = if (kind == CallKind.Mutation) landed else null,
    )

  /// docs/spec/runtime/kotlin.yaml, Main; docs/spec/queries/watches.yaml, Transition, Taken; docs/spec/mutations/settlement.yaml, Answered; docs/spec/fields/base.yaml, Device
  private fun land(turn: Turn, stood: Long?) {
    val lands = turn.landing.isNotEmpty() || stood != null || turn.took > 0
    if (!lands && turn.callSettled.isEmpty() && turn.laid.isEmpty()) return
    val at = stamp
    taken.turn(turn.callSettled, turn.laid) {
      if (lands && state is State.Open) taken.land(at, turn.landing, turn.took)
    }
  }

  /// docs/spec/runtime/kotlin.yaml, Main
  private fun perform(effect: CoreEffect, turn: Turn) {
    when (effect) {
      is CoreEffect.Settle -> {
        laid.remove(effect.call)?.let { turn.laid.add(Optimism.Settled(it, answered = effect.answer is CoreAnswer.Returned)) }
        val awaited = answers.remove(effect.call) ?: return
        val answer = effect.answer
        val settle = {
          if (answer is CoreAnswer.Failed) {
            awaited.answered.completeExceptionally(StoreFailure(answer.failure))
          } else {
            awaited.answered.complete(answer)
          }
        }
        (if (awaited.asker == Asker.Host) turn.hostSettled else turn.callSettled).add { settle() }
      }
      is CoreEffect.Connect, is CoreEffect.Send, is CoreEffect.Cancel, is CoreEffect.Close, is CoreEffect.Auth,
      is CoreEffect.Upload, is CoreEffect.Download, is CoreEffect.Fetch, is CoreEffect.Slot, is CoreEffect.Fill,
      is CoreEffect.Empty, is CoreEffect.Mark, is CoreEffect.Browse, is CoreEffect.Advertise, is CoreEffect.Unlisten ->
        if (state is State.Open) platform(effect) else if (effect is CoreEffect.Fill) effect.secret.fill(0)
      is CoreEffect.Taken -> Unit
      is CoreEffect.Identity ->
        when (val reported = effect.reported) {
          is Reported.Signed -> Unit
          // docs/spec/storage/owner.yaml, Lease
          is Reported.Account ->
            if (reported.waits) {
              fail(StoreFailure(Failure(code = "EMBEDDED_INVARIANT", message = "the core reported an account wait to a store's only client")))
            }
        }
      is CoreEffect.Holder -> Unit
      is CoreEffect.Attend -> Unit
      is CoreEffect.Deposed -> Unit
      is CoreEffect.Moved -> Unit
      is CoreEffect.Trace -> Log.e("ConvexEmbedded", lines.failed(effect.span, effect.failure))
      is CoreEffect.Span -> spans?.span(effect.span)
      is CoreEffect.Log -> Unit
      is CoreEffect.Tick -> effect.tick.events.mapNotNull(lines::refused).forEach { Log.e("ConvexEmbedded", it) }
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
              ?.let { deposit ->
                // docs/spec/queries/watches.yaml, Urls
                val shown = effect.owed?.let { owed -> { scope.launch { give(CoreInput.Shown(subscriber, owed)) }; Unit } }
                turn.landing.add(Hand(subscriber, deposit, shown, taken::handed))
              }
          }
        }
      is CoreEffect.Urls -> Unit
      // docs/spec/runtime/calls.yaml, Ended
      is CoreEffect.Ended -> fail(StoreFailure(effect.failure))
      is CoreEffect.Terminal -> Log.e("ConvexEmbedded", lines.ended(effect.failure))
      is CoreEffect.Landed -> stamp = effect.at
      is CoreEffect.Took -> turn.took += effect.writes.toInt()
      is CoreEffect.Keyed -> Unit
      is CoreEffect.Share -> share(effect.link)
      is CoreEffect.Listen -> Unit
      is CoreEffect.Dial -> Unit
      is CoreEffect.Transmit -> Unit
      is CoreEffect.Channel -> Unit
      is CoreEffect.Unlink -> Unit
      is CoreEffect.Peers -> peers.value = PeersState(effect.report)
      is CoreEffect.Keys -> keys.value = effect.report
    }
  }

  /// docs/spec/runtime/calls.yaml, Performed
  private fun platform(effect: CoreEffect) {
    if (effect is CoreEffect.Auth) identity.token(effect.op, effect.forceRefreshToken) else platform?.perform(effect)
  }

  /// docs/spec/runtime/kotlin.yaml, Sheet
  private fun share(link: String) {
    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link)
    try {
      context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (error: RuntimeException) {
      Log.e("ConvexEmbedded", "keys.share: ${error.javaClass.simpleName}")
    }
  }

  /// docs/spec/runtime/kotlin.yaml, Closed; docs/spec/storage/end.md, Unknown
  fun fail(error: Throwable) {
    val handle = when (val now = state) {
      is State.Asked -> null
      is State.Open -> now.handle
      is State.Ended, is State.Fenced, is State.Closed -> return
    }
    val ended = error as? StoreFailure
      ?: (error as? WireFailure)?.let { StoreFailure(it.failure) }
      ?: StoreFailure(Failure(code = "EMBEDDED_RUNTIME", message = "embedded store ended: $error"))
    val unknown = StoreFailure(Failure(code = "EMBEDDED_COMMIT_INDETERMINATE", message = ended.failure.message))
    state = State.Ended(handle, ended)
    taken.clear()
    unlaid()
    for (awaited in answers.values) awaited.answered.completeExceptionally(if (awaited.asker == Asker.Write) unknown else ended)
    answers.clear()
    onEnded?.invoke(ended)
  }

  /// docs/spec/mutations/optimistic.yaml, Native; docs/spec/runtime/kotlin.yaml, Optimistic
  private fun unlaid() {
    if (laid.isEmpty()) return
    val dropped = laid.values.map { Optimism.Settled(it, answered = false) }
    laid.clear()
    taken.turn(laid = dropped) {}
  }

  /// docs/spec/storage/durability.md, Edges; docs/spec/search/vector.yaml, Pressure
  private fun observe(context: Context) {
    val callbacks = object : ComponentCallbacks2 {
      @Suppress("DEPRECATION")
      override fun onTrimMemory(level: Int) {
        if (level == ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN) {
          scope.launch { runCatching { flush() } }
        } else if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) {
          scope.launch { give(CoreInput.Pressed) }
        }
      }

      override fun onConfigurationChanged(newConfig: Configuration) = Unit

      @Deprecated("Deprecated in Java")
      override fun onLowMemory() {
        scope.launch { give(CoreInput.Pressed) }
      }
    }
    context.registerComponentCallbacks(callbacks)
    edges = context to callbacks
    val shown = object : DefaultLifecycleObserver {
      override fun onStart(owner: LifecycleOwner) = show(true)

      override fun onStop(owner: LifecycleOwner) = show(false)
    }
    this.shown = shown
    Handler(Looper.getMainLooper()).post { ProcessLifecycleOwner.get().lifecycle.addObserver(shown) }
  }

  /// docs/spec/runtime/calls.yaml, Visible
  private fun show(visible: Boolean) {
    val provider = identity.current ?: return
    scope.launch { give(CoreInput.Visibility(provider, visible)) }
  }

  /// docs/spec/storage/close.md, Flush, Inputs
  suspend fun flush() {
    ask { CoreInput.Flush(it) }
  }

  /// docs/spec/storage/close.md, Inputs
  suspend fun clear() {
    ask { CoreInput.Reset(it) }
  }

  /// docs/spec/runtime/kotlin.yaml, Uploaded
  suspend fun upload(bytes: ByteArray, url: String, contentType: String): String {
    val path = runCatching { URI(url).path }.getOrNull().orEmpty()
    if (!path.startsWith(UPLOADS)) {
      throw StoreFailure(Failure(code = "EMBEDDED_INVALID_ARGUMENT", message = "Embedded upload URL is not local to this runtime."))
    }
    val stage = (ask { CoreInput.Stage(it, path.removePrefix(UPLOADS)) } as? CoreAnswer.Transfer)?.transfer
      ?: throw StoreFailure(Failure(code = "EMBEDDED_INVARIANT", message = "the core answered another call"))
    val chunk = stage.chunk.toInt()
    try {
      withContext(host) {
        if (state !is State.Open) throw refusal
        val piece = ByteBuffer.allocateDirect(chunk)
        for (at in bytes.indices step chunk) {
          piece.clear()
          piece.put(bytes, at, minOf(chunk, bytes.size - at))
          Native.transferAppend(handle, stage.op.toInt(), piece, piece.position())
        }
      }
    } catch (error: Throwable) {
      withContext(NonCancellable + host) { give(CoreInput.Release(stage.op)) }
      throw error
    }
    val storageId = Minted.text("_storage", ByteArray(16).also { SecureRandom().nextBytes(it) })
    val now = System.currentTimeMillis()
    ask {
      CoreInput.Write(
        it,
        stage.op,
        FileStoreInput(storageId, createdTime = now, updatedTime = now, contentType = contentType),
      )
    }
    return storageId
  }

  /// docs/spec/runtime/kotlin.yaml, Closed; docs/spec/storage/close.md, Settled
  suspend fun close() {
    fenced().await()
  }

  /// docs/spec/runtime/kotlin.yaml, Closed
  private suspend fun fenced(): Deferred<Unit> =
    awaited(state)
      ?: try {
        withContext(host) { awaited(state) ?: fence() }
      } catch (error: CancellationException) {
        currentCoroutineContext().ensureActive()
        awaited(state) ?: throw error
      }

  /// docs/spec/runtime/kotlin.yaml, Closed
  private fun awaited(now: State): Deferred<Unit>? =
    when (now) {
      is State.Fenced -> now.done
      is State.Closed -> CompletableDeferred<Unit>().apply { completeWith(now.outcome) }
      is State.Asked, is State.Open, is State.Ended -> null
    }

  /// docs/spec/runtime/kotlin.yaml, Closed
  private fun fence(): Deferred<Unit> {
    val handle = when (val now = state) {
      is State.Open -> now.handle
      is State.Ended -> now.handle
      is State.Asked, is State.Fenced, is State.Closed -> null
    }
    val done = CompletableDeferred<Unit>()
    state = State.Fenced(done)
    taken.clear()
    edges?.let { (context, callbacks) -> context.unregisterComponentCallbacks(callbacks) }
    edges = null
    shown?.let { shown -> Handler(Looper.getMainLooper()).post { ProcessLifecycleOwner.get().lifecycle.removeObserver(shown) } }
    shown = null
    platform?.close()
    scope.launch {
      val outcome = runCatching { if (handle != null) Native.closed(handle) else Unit }
      for (awaited in answers.values) awaited.answered.completeExceptionally(StoreFailure(ENDED))
      answers.clear()
      unlaid()
      state = State.Closed(outcome)
      done.completeWith(outcome)
      release()
    }
    return done
  }

  /// docs/spec/runtime/kotlin.yaml, Closed
  private fun opened(handle: Long) {
    state = (state as? State.Ended)?.copy(handle = handle) ?: State.Open(handle)
  }

  private fun release() {
    scope.cancel()
    executor.shutdown()
  }

  private suspend fun start(app: EmbeddedApp) {
    // docs/spec/runtime/kotlin.yaml, Opened
    val calls = withContext(host) {
      if (spans != null) give(CoreInput.Observe(peers = false, keys = false, spans = true))
      val install = open { CoreInput.Install(it, app.root, emptyList(), key = key, cache = cache) }
      val arrive = open { CoreInput.Arrive(it, hosted = deployment != null) }
      give(CoreInput.Jobs(local = deployment != null))
      if (deployment == null) give(CoreInput.Network(false))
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
    /// docs/spec/runtime/kotlin.yaml, Opened
    suspend fun open(
      store: EmbeddedStore,
      deployment: Deployment?,
      taken: Taken,
      exporter: SpanExporter?,
    ): Device = coroutineScope {
      mark("open")
      try {
        Native.admit(Contract.BRIDGE, Contract.WIRE, Contract.STORAGE)
      } catch (error: IllegalStateException) {
        throw StoreFailure.bridge(error.message ?: "the native library was not admitted")
      }
      // docs/spec/runtime/kotlin.yaml, Opened
      val placing = async { runCatching { Native.mapped(store.root) }.also { mark("mapped") } }
      val dialed = deployment?.let { Native.dial(it.url, it.clientId) }?.split('\u0000', limit = 2)
      val device = Device(deployment, taken, store.application, exporter?.let(::Spans))
      device.cache = store.cache
      val slot = Slot(store.path, device.context.noBackupFilesDir)
      val platform = Platform(device, device.context, slot)
      device.platform = platform
      if (dialed != null) device.scope.launch { platform.sockets.prime(dialed[0], dialed[1]) }
      try {
        val key = withContext(Dispatchers.IO) {
          try {
            Platform.key(slot, store.name)
          } catch (error: Slot.Refused) {
            throw StoreFailure(Failure(message = error.message ?: error.code, code = error.code))
          }
        }
        try {
          val handle = Native.opened(store.path, store.name, UNAUTHENTICATED, key, device.performer)
          withContext(device.host) { device.opened(handle) }
        } finally {
          key.fill(0)
        }
        mark("opened")
      } catch (error: Exception) {
        placing.cancel()
        withContext(NonCancellable + device.host) { platform.close() }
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

    internal fun mark(name: String) = Platform.mark(name)

    private const val TAG = "ConvexEmbedded"
    private const val UNAUTHENTICATED = "unauthenticated"
    /// docs/spec/runtime/kotlin.yaml, Uploaded
    private const val UPLOADS = "/__convex_embedded/upload/"
    private val ENDED = Failure(code = "EMBEDDED_CLOSED", message = "method called after shutdown began")
  }
}

/** docs/spec/mutations/settlement.yaml, Logged */
internal class Lines(private val debuggable: Boolean) {
  fun refused(event: TickEvent): String? =
    when (event) {
      is TickEvent.Settlement ->
        event.settlement.takeIf { it.outcome == Outcome.Rejected }?.let {
          val code = it.cause?.code ?: it.code ?: "EMBEDDED_REJECTED"
          // docs/spec/fields/sealed.yaml, Quoted
          val reason = it.cause?.message ?: code
          "[CONVEX M(${it.functionName})] $code${shown(": ", reason)} (mutation ${it.mutationId})"
        }
      is TickEvent.Result, is TickEvent.Refusal, is TickEvent.Revision, is TickEvent.Diagnostic,
      is TickEvent.PushError -> null
    }

  fun failed(span: String, failure: Failure): String = "$span: ${failure.code ?: ""}${shown(" ", failure.message)}"

  fun ended(failure: Failure): String = failed("replication.ended", failure)

  private fun shown(separator: String, message: String): String = if (debuggable) separator + message else ""
}

/// docs/spec/runtime/kotlin.yaml, Main; docs/spec/storage/end.md, Unknown
private enum class Asker { Host, Read, Write }

private class Awaited(val answered: CompletableDeferred<CoreAnswer>, val asker: Asker)

/// docs/spec/runtime/kotlin.yaml, Main
private class Turn {
  val landing = ArrayList<Hand>()
  val callSettled = ArrayList<() -> Unit>()
  /// docs/spec/mutations/optimistic.yaml, Native
  val laid = ArrayList<Optimism.Settled>()
  val hostSettled = ArrayList<() -> Unit>()
  var took = 0
}

/** docs/spec/queries/watches.yaml, Urls, Transition */
internal class Hand(
  val subscriber: Long,
  private val deposit: () -> (() -> Unit)?,
  private val told: (() -> Unit)?,
  private val handed: (() -> Unit) -> Unit,
) : Released {
  override fun hand() {
    deposit()?.let(handed)
  }

  override fun shown() {
    told?.invoke()
  }
}

/** docs/spec/queries/watches.yaml, Taken, Transition; docs/spec/runtime/kotlin.yaml, Transitioned */
internal class Taken {
  private val hold = Native.holdOpen()
  /// docs/spec/runtime/kotlin.yaml, Subscribed, Closed
  val lifetime = Lifetime()
  /// docs/spec/mutations/optimistic.yaml, Native
  val optimism = Optimism(lifetime)
  private val resumes = ArrayList<() -> Unit>()
  /// docs/spec/runtime/kotlin.yaml, Transitioned
  val transitions = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
  private var state = State.Idle

  /// docs/spec/runtime/kotlin.yaml, Transitioned
  private enum class State { Idle, Handed }

  /// docs/spec/runtime/kotlin.yaml, Main; docs/spec/mutations/settlement.yaml, Answered
  fun turn(settled: List<() -> Unit> = emptyList(), laid: List<Optimism.Settled> = emptyList(), deposit: () -> Unit) {
    Dispatchers.Main.dispatch(
      EmptyCoroutineContext,
      Runnable {
        deposit()
        val releases = LongArray(1)
        val holding = Native.holdHeld(hold, releases)
        if (optimism.land(laid, releases[0], holding)) state = State.Handed
        val ready = resumes.toList()
        resumes.clear()
        for (resume in ready) resume()
        if (state == State.Handed) {
          state = State.Idle
          transitions.tryEmit(Unit)
        }
        if (settled.isNotEmpty()) Dispatchers.Main.dispatch(EmptyCoroutineContext, Runnable { for (settle in settled) settle() })
      },
    )
  }

  fun handed(resume: () -> Unit) {
    state = State.Handed
    resumes.add(resume)
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  fun laid(handed: Boolean) {
    if (handed) transitions.tryEmit(Unit)
  }

  fun make(): Long? {
    val landed = LongArray(1)
    return if (Native.holdMake(hold, landed)) landed[0] else null
  }

  fun unmake() {
    if (Native.holdUnmake(hold)) turn { Native.holdRelease(hold) }
  }

  fun land(landed: Long?, hands: List<Hand>, took: Int) {
    val subscribers = LongArray(hands.size) { hands[it].subscriber }
    Native.holdLand(hold, landed != null, landed ?: 0L, took, subscribers, hands.toTypedArray<Released>())
  }

  fun clear() {
    Native.holdClear(hold)
  }

  fun close() {
    Native.holdClose(hold)
  }
}

private suspend fun settling(start: (Settled) -> Unit): Long =
  suspendCancellableCoroutine { continuation ->
    try {
      start(
        Settled { handle, error ->
          if (error == null) continuation.resume(handle) else continuation.resumeWithException(StoreFailure.bridge(error))
        },
      )
    } catch (error: IllegalStateException) {
      continuation.resumeWithException(StoreFailure(error.message ?: "the store failed"))
    }
  }

/// docs/spec/runtime/kotlin.yaml, Opened
private suspend fun Native.opened(
  path: String,
  selectorKey: String,
  defaultIdentityKey: String,
  key: ByteArray,
  performer: Performer,
): Long = settling { open(path, selectorKey, defaultIdentityKey, key, performer, it) }

/// docs/spec/runtime/kotlin.yaml, Opened, Store
private suspend fun Native.mapped(root: String): EmbeddedApp =
  suspendCancellableCoroutine { continuation ->
    try {
      map(root) { graph, schema, store, error ->
        if (error != null || graph == null || schema == null || store == null) {
          continuation.resumeWithException(StoreFailure.bridge(error ?: "the pack was not read"))
        } else {
          continuation.resume(EmbeddedApp(root, schema, graph, store))
        }
      }
    } catch (error: IllegalStateException) {
      continuation.resumeWithException(StoreFailure(error.message ?: "the pack was not read"))
    }
  }

/// docs/spec/runtime/kotlin.yaml, Closed
private suspend fun Native.closed(handle: Long) {
  settling { close(handle, it) }
}
