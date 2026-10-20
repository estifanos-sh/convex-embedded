package dev.convex.embedded

import dev.convex.embedded.mobile.Native
import dev.convex.embedded.mobile.closed
import dev.convex.embedded.mobile.opened
import dev.convex.embedded.mobile.placed
import dev.convex.embedded.mobile.Performer
import dev.convex.embedded.mobile.Settle
import dev.convex.embedded.wire.CallKind
import dev.convex.embedded.wire.CallRequest
import dev.convex.embedded.wire.Calls
import dev.convex.embedded.wire.Contract
import dev.convex.embedded.wire.CoreAnswer
import dev.convex.embedded.wire.CoreEffect
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.Failure
import dev.convex.embedded.wire.PushCall
import dev.convex.embedded.wire.Read
import dev.convex.embedded.wire.Reply
import dev.convex.embedded.wire.ReadAnswer
import dev.convex.embedded.wire.RemoteOptions
import dev.convex.embedded.wire.Stand
import dev.convex.embedded.wire.Status
import dev.convex.embedded.wire.Transport
import dev.convex.embedded.wire.Value
import dev.convex.embedded.wire.Writer
import dev.convex.embedded.wire.readEffect
import dev.convex.embedded.wire.writeInput
import android.util.Log
import dev.convex.android.EmbeddedStore
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.Executors
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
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

/** One function of the application's pack, as the core describes it. */
internal class Described(val name: String, val kind: String, val internal: Boolean, val local: Boolean)

/** The handler of one watch: the answers the core releases to its subscriber, `null` while it loads. */
internal interface Watching {
  fun publish(answer: CoreAnswer?)
}

/**
 * A store opened on this device: its core, which runs on a thread the library owns and hands this
 * class each turn's effects, and the one serial thread of this class's host code, which performs
 * them and takes every event that reaches it (sockets, transfers, the application's calls). No
 * state of the class is touched from another thread.
 */
internal class Device private constructor(
  val deployment: Deployment?,
) : Transport {
  var handle: Long = 0L
    private set

  private lateinit var app: EmbeddedApp

  val schemaHash: String get() = app.schemaHash
  val moduleGraphHash: String get() = app.moduleGraphHash

  private val executor = Executors.newSingleThreadExecutor { Thread(it, "convex-embedded-host") }
  val host = executor.asCoroutineDispatcher()
  val scope = CoroutineScope(SupervisorJob() + host)

  private val calls = Calls(this)
  private var issued = 0L
  private val answers = HashMap<Long, CompletableDeferred<CoreAnswer>>()
  private val watches = HashMap<Long, Watching>()
  private var watched = 0L
  private val ids = UUID.randomUUID().toString()
  private var mutations = 0L

  /** The state of the host. */
  var state: State = State.Open
    private set

  sealed interface State {
    data object Open : State

    data class Closed(val error: Throwable?) : State
  }

  val sockets = Sockets(this)
  val transfers = Transfers(this)
  val identity = Identity(this)
  var functions: Map<String, Described> = emptyMap()
    private set
  /** Where replication stands, each time the core reports it moved. */
  var onStatus: ((Status) -> Unit)? = null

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

  /** Queues `input` for the core's next turn. */
  fun give(input: CoreInput) {
    if (state != State.Open) return
    val out = Writer()
    writeInput(out, input)
    val bytes = out.finish()
    val buffer = ByteBuffer.allocateDirect(bytes.size)
    buffer.put(bytes)
    buffer.flip()
    try {
      Native.give(handle, buffer, bytes.size)
    } catch (error: IllegalStateException) {
      fail(StoreFailure.bridge(error.message ?: "the store failed"))
    }
  }

  /** Where the core's thread hands each turn's effects: performed in order on this class's thread. */
  private val performer = Performer { turn ->
    val reply = ByteArray(turn.remaining())
    turn.get(reply)
    scope.launch {
      try {
        for (effect in effects(reply)) perform(effect)
      } catch (error: Exception) {
        fail(error)
      }
    }
  }

  /** The answer to the call `build` makes under a fresh id. */
  suspend fun ask(build: (Long) -> CoreInput): CoreAnswer {
    val (call, answered) = open(build)
    try {
      return answered.await()
    } finally {
      settled(call)
    }
  }

  /** Whether the call's caller is gone: a call not yet granted never runs. */
  fun abandon(call: Long) = give(CoreInput.Abandon(call))

  /** Makes a call and returns its id with the answer it will settle. */
  fun open(build: (Long) -> CoreInput): Pair<Long, CompletableDeferred<CoreAnswer>> {
    val call = ++issued
    val answered = CompletableDeferred<CoreAnswer>()
    val closed = state as? State.Closed
    if (closed != null) {
      answered.completeExceptionally(closed.error ?: StoreFailure(ENDED))
      return call to answered
    }
    answers[call] = answered
    give(build(call))
    return call to answered
  }

  fun settled(call: Long) {
    answers.remove(call)
  }

  fun watching(handler: Watching): Long {
    watched += 1
    watches[watched] = handler
    return watched
  }

  fun unwatch(watch: Long) {
    watches.remove(watch)
    give(CoreInput.Unwatch(watch))
  }

  fun mutationId(): String = "$ids:${mutations++}"

  /** A call's request: its name, its arguments' encoding and what the store must stand as. */
  fun request(kind: CallKind, name: String, args: ByteArray, mutation: String? = null): CallRequest =
    CallRequest(
      kind = kind,
      name = name,
      args = args,
      stand = identity.stand,
      push = mutation?.let { PushCall(it, name, "rng:${UUID.randomUUID()}") },
    )

  /** What the core describes of a function: absent for one the pack does not register. */
  fun described(name: String): Described? =
    functions[if (name.endsWith(":default")) name.dropLast(8) else name]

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

  private fun perform(effect: CoreEffect) {
    when (effect) {
      is CoreEffect.Settle -> {
        val answered = answers.remove(effect.call) ?: return
        val answer = effect.answer
        if (answer is CoreAnswer.Failed) {
          answered.completeExceptionally(StoreFailure(answer.failure))
        } else {
          answered.complete(answer)
        }
      }
      is CoreEffect.Connect -> sockets.connect(effect.socket, effect.url, effect.convexClientHeader)
      is CoreEffect.Send -> sockets.send(effect.socket, effect.message)
      is CoreEffect.Taken -> Unit
      is CoreEffect.Cancel -> transfers.cancel(effect.op)
      is CoreEffect.Close -> sockets.close(effect.socket)
      is CoreEffect.Auth -> identity.token(effect.op, effect.provider, effect.forceRefreshToken)
      is CoreEffect.Upload -> transfers.upload(effect.op, effect.upload)
      is CoreEffect.Download -> transfers.download(effect.op, effect.url, effect.chunk)
      is CoreEffect.Identity -> Unit
      is CoreEffect.Moved -> Unit
      is CoreEffect.Trace -> Unit
      is CoreEffect.Tick -> Unit
      is CoreEffect.Status -> onStatus?.invoke(effect.status)
      is CoreEffect.Publish -> watches[effect.watch]?.publish(effect.answer)
      is CoreEffect.Fetch -> transfers.fetch(effect.op, effect.request)
      is CoreEffect.Ended -> {
        Log.e("ConvexEmbedded", effect.failure.message)
        if (effect.failure.code in REOPEN) fail(StoreFailure(effect.failure))
      }
    }
  }

  /**
   * Replicates with the deployment as the provider installed now: the core attaches, pulls,
   * restarts after a failure on its reconnect clock, and starts again under another provider.
   */
  suspend fun replicate() {
    val deployment = deployment ?: return
    try {
      ask {
        CoreInput.Start(
          it,
          RemoteOptions(
            url = deployment.url,
            schemaHash = schemaHash,
            moduleGraphHash = moduleGraphHash,
            contractId = Contract.WIRE,
            convexClientHeader = deployment.clientId,
            provider = identity.current.takeIf { provider -> provider != 0L },
          ),
        )
      }
    } catch (error: StoreFailure) {
      Log.e("ConvexEmbedded", error.failure.message)
    }
  }

  /** The core or this host failed: everything waiting on the core is refused with `error`. */
  fun fail(error: Throwable) {
    if (state !is State.Open) return
    state = State.Closed(error)
    for (answered in answers.values) answered.completeExceptionally(error)
    answers.clear()
  }

  suspend fun flush() {
    ask { CoreInput.Flush(it) }
  }

  /** Closes the store once every write is durable and releases everything the host holds. */
  suspend fun close() {
    val closing = withContext(host) {
      if (state !is State.Open) return@withContext false
      state = State.Closed(null)
      transfers.abort()
      sockets.closeAll()
      for (answered in answers.values) answered.completeExceptionally(StoreFailure(ENDED))
      answers.clear()
      true
    }
    if (!closing) return
    Native.closed(handle)
    release()
  }

  private fun release() {
    scope.cancel()
    executor.shutdown()
  }

  private suspend fun start() {
    setup()
    ask { CoreInput.Install(it, app.root, emptyList()) }
    functions = describe(calls.read(listOf(Read.Functions)))
    give(CoreInput.Jobs(local = deployment != null))
    replicate()
  }

  /** Sets the store up with the application's schema, its encoding passed through as the pack holds it. */
  private suspend fun setup() {
    val out = Writer()
    out.u32(SETUP)
    out.raw(app.schema)
    Reply.read(call(out.finish())) { }
  }

  private fun describe(answers: List<ReadAnswer>): Map<String, Described> {
    val value = (answers.singleOrNull() as? ReadAnswer.Value)?.value as? Value.Arr ?: return emptyMap()
    val found = HashMap<String, Described>()
    for (item in value.items) {
      val fields = (item as? Value.Obj)?.fields ?: continue
      val name = (fields["name"] as? Value.Str)?.value ?: continue
      val kind = (fields["kind"] as? Value.Str)?.value ?: continue
      found[name] = Described(
        name,
        kind,
        internal = (fields["internal"] as? Value.Bool)?.value == true,
        local = (fields["placement"] as? Value.Str)?.value == "local",
      )
    }
    return found
  }

  companion object {
    /**
     * Opens the store `store` names and installs the application's functions in its core, its pack
     * placed while the store opens.
     */
    suspend fun open(store: EmbeddedStore, deployment: Deployment?): Device = coroutineScope {
      require(
        Native.bridgeContractId() == Contract.BRIDGE &&
          Native.wireContractId() == Contract.WIRE &&
          Native.storageBindingContractId() == Contract.STORAGE,
      ) { "the native library was not built from this package" }
      // Held as a result, so a failed placing leaves the open it runs beside to finish and be closed.
      val placing = async { runCatching { Native.placed(store.assets, store.pack, store.placed) } }
      val device = Device(deployment)
      try {
        device.handle = Native.opened(store.path, store.path, UNAUTHENTICATED, device.performer)
      } catch (error: Exception) {
        placing.cancel()
        device.release()
        throw error
      }
      try {
        device.app = placing.await().getOrThrow()
        device.start()
      } catch (error: Exception) {
        device.close()
        throw error
      }
      device
    }

    /** The index of the store's `setup` call, as the generated `requestSetup` writes it. */
    private const val SETUP = 0L

    private const val UNAUTHENTICATED = "unauthenticated"
    private val ENDED = Failure(code = "EMBEDDED_STORE_ENDED", message = "the store was closed")
    /** The terminal failures of a store its owner must reopen. */
    private val REOPEN = listOf("EMBEDDED_COMMIT_INDETERMINATE", "EMBEDDED_STORE_ENDED")
  }
}
