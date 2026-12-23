package sh.estifanos.convex.embedded.platform

import android.content.Context
import android.util.Log
import sh.estifanos.convex.embedded.host.Native
import sh.estifanos.convex.embedded.wire.CoreEffect
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.HostFailure
import sh.estifanos.convex.embedded.wire.HostFailureKind
import sh.estifanos.convex.embedded.wire.Reply
import sh.estifanos.convex.embedded.wire.readEffect
import java.security.SecureRandom
import java.util.concurrent.Executor
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/// docs/spec/runtime/kotlin.yaml, Serial
internal interface Owner {
  /// docs/spec/runtime/kotlin.yaml, Serial
  val executor: Executor
  val host: CoroutineDispatcher
  val scope: CoroutineScope

  /// docs/spec/runtime/kotlin.yaml, Serial
  val handle: Long

  /// docs/spec/runtime/kotlin.yaml, Serial
  fun give(input: CoreInput): Long
}

/// docs/spec/runtime/native.yaml, Platform; docs/spec/runtime/calls.yaml, Performed
internal class Platform(private val owner: Owner, private val context: Context, private val slot: Slot) {
  val sockets = Sockets(owner)
  private val transfers = Transfers(owner)
  private var nearby: Nearby? = null

  /** docs/spec/storage/durability.md, Marker */
  private val slots = Dispatchers.IO.limitedParallelism(1)
  private val reports = object : Reports {
    override val executor = owner.executor

    override fun post(work: () -> Unit) {
      owner.scope.launch { work() }
    }

    override fun found(key: ByteArray, addresses: ByteArray) {
      owner.give(CoreInput.Found(key, addresses))
    }

    override fun browsed() {
      owner.give(CoreInput.Browsed)
    }
  }

  /// docs/spec/runtime/calls.yaml, Performed
  fun perform(effect: CoreEffect) {
    when (effect) {
      is CoreEffect.Connect -> {
        mark("connect")
        sockets.connect(effect.socket, effect.url, effect.convexClientHeader)
      }
      is CoreEffect.Send -> sockets.send(effect.socket, effect.message)
      is CoreEffect.Close -> sockets.close(effect.socket)
      is CoreEffect.Cancel -> transfers.cancel(effect.op)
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
        nearby = if (Nearby.permitted(context)) Nearby(reports, context, effect.key, effect.port.toInt()) else null
      }
      is CoreEffect.Unlisten -> {
        nearby?.close()
        nearby = null
      }
      is CoreEffect.Settle, is CoreEffect.Taken, is CoreEffect.Auth, is CoreEffect.Identity, is CoreEffect.Holder,
      is CoreEffect.Attend, is CoreEffect.Deposed, is CoreEffect.Moved, is CoreEffect.Trace, is CoreEffect.Span,
      is CoreEffect.Landed, is CoreEffect.Publish, is CoreEffect.Urls, is CoreEffect.Log, is CoreEffect.Tick,
      is CoreEffect.Status, is CoreEffect.Migrated, is CoreEffect.Ended, is CoreEffect.Terminal, is CoreEffect.Took,
      is CoreEffect.Keyed, is CoreEffect.Share, is CoreEffect.Listen, is CoreEffect.Dial, is CoreEffect.Transmit,
      is CoreEffect.Channel, is CoreEffect.Unlink, is CoreEffect.Peers, is CoreEffect.Keys -> Unit
    }
  }

  /// docs/spec/runtime/kotlin.yaml, Closed
  fun close() {
    transfers.abort()
    sockets.closeAll()
    nearby?.close()
    nearby = null
  }

  /// docs/spec/runtime/calls.yaml, Slots; docs/spec/sync/keys.yaml, Slot
  private fun slotted(op: Long, name: String, synced: Boolean, count: Long?) {
    val held = if (synced) Synced(context, slot) else null
    owner.scope.launch(slots) {
      val input = try {
        val secret = when {
          held != null -> held.read(name)
          count != null -> slot.device(name, count)
          else -> slot.read(name)
        }
        CoreInput.Slotted(op, secret = secret, marker = true)
      } catch (error: Exception) {
        CoreInput.Slotted(op, failure = refused(error), marker = true)
      }
      try {
        withContext(owner.host) { owner.give(input) }
      } finally {
        input.secret?.fill(0)
      }
    }
  }

  /// docs/spec/runtime/calls.yaml, Slots; docs/spec/sync/keys.yaml, Slot
  private fun filled(op: Long, name: String, secret: ByteArray, synced: Boolean, count: Long?) {
    val held = if (synced) Synced(context, slot) else null
    owner.scope.launch(slots) {
      val input = try {
        if (held != null) held.fill(name, secret) else slot.fill(name, secret, count)
        CoreInput.Filled(op)
      } catch (error: Exception) {
        CoreInput.Filled(op, failure = refused(error))
      } finally {
        secret.fill(0)
      }
      withContext(owner.host) { owner.give(input) }
    }
  }

  /// docs/spec/runtime/calls.yaml, Slots; docs/spec/sync/keys.yaml, Slot
  private fun emptied(op: Long, name: String, synced: Boolean) {
    val held = if (synced) Synced(context, slot) else null
    owner.scope.launch(slots) {
      val input = try {
        if (held != null) held.empty(name) else slot.empty(name)
        CoreInput.Emptied(op)
      } catch (error: Exception) {
        CoreInput.Emptied(op, failure = refused(error))
      }
      withContext(owner.host) { owner.give(input) }
    }
  }

  /** docs/spec/storage/durability.md, Marker */
  private fun marked(op: Long, name: String, count: Long) {
    owner.scope.launch(slots) {
      val input = try {
        slot.mark(name, count)
        CoreInput.Marked(op)
      } catch (error: Exception) {
        CoreInput.Marked(op, failure = refused(error))
      }
      withContext(owner.host) { owner.give(input) }
    }
  }

  private fun refused(error: Exception) =
    HostFailure(HostFailureKind.Refused, error.message ?: error.javaClass.simpleName)

  companion object {
    private const val TAG = "ConvexEmbedded"

    fun mark(name: String) {
      if (Log.isLoggable(TAG, Log.DEBUG)) Log.d(TAG, "launch $name")
    }

    /// docs/spec/runtime/calls.yaml, Exchange
    fun effects(reply: ByteArray): List<CoreEffect> =
      Reply.read(reply) { input ->
        input.bool()
        if (input.bool()) input.f64()
        val out = ArrayList<CoreEffect>()
        while (!input.done) out.add(readEffect(input))
        out
      }

    /// docs/spec/runtime/kotlin.yaml, Opened; docs/spec/storage/cipher.md, Key; docs/spec/runtime/host.yaml, Selected
    fun key(slot: Slot, store: String): ByteArray {
      val name = Native.storeSlot(store)
      slot.read(name)?.let { return it }
      val drawn = ByteArray(32).also { SecureRandom().nextBytes(it) }
      try {
        slot.fill(name, drawn)
      } catch (error: Exception) {
        drawn.fill(0)
        throw Slot.Refused(Slot.STORAGE, error)
      }
      return drawn
    }
  }
}
