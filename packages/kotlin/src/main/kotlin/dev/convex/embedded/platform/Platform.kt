package dev.convex.embedded.platform

import android.content.Context
import android.util.Log
import dev.convex.embedded.host.Native
import dev.convex.embedded.wire.CoreEffect
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.HostFailure
import dev.convex.embedded.wire.HostFailureKind
import dev.convex.embedded.wire.Reply
import dev.convex.embedded.wire.readEffect
import java.security.SecureRandom
import java.util.concurrent.Executor
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What a store's platform hands its completions to: the one serial thread every completion runs on. */
internal interface Owner {
  /** The serial thread, as an executor and as a dispatcher. */
  val executor: Executor
  val host: CoroutineDispatcher
  val scope: CoroutineScope

  /** The native host's number while it holds a store, else 0, which the native side refuses. */
  val handle: Long

  /** On the serial thread: queues `input` for the core's next turn; the number the core gave a call or watch it opens. */
  fun give(input: CoreInput): Long
}

/**
 * The IO ends a store's core asks of Android (`BINDING_DECLARATION.performer`): the replication
 * socket, transfers and fetches, the secret slots and their markers, and the local network's
 * DNS-SD (docs/spec/sync/peers.yaml, Advertised), each completion handed to [owner] on its
 * thread. The library's `Device` and React Native's module each perform a store's effects through
 * one.
 */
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

  /** On the owner's thread: performs one effect the core asks of the platform; any other is not its. */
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
        nearby = Nearby(reports, context, effect.key, effect.port.toInt())
      }
      is CoreEffect.Unlisten -> {
        nearby?.close()
        nearby = null
      }
      else -> Unit
    }
  }

  /** On the owner's thread: the store closes, so no completion reaches the core again. */
  fun close() {
    transfers.abort()
    sockets.closeAll()
    nearby?.close()
    nearby = null
  }

  /** Reads the secret slot [name] on [slots], answered `slotted` (docs/spec/sync/keys.yaml, Slot). */
  private fun slotted(op: Long, name: String, synced: Boolean, count: Long?) {
    val held = if (synced) Synced(context, slot) else null
    owner.scope.launch(slots) {
      val input = try {
        val secret = when {
          held != null -> held.read(name)
          count != null -> slot.device(name, count)
          else -> slot.read(name)
        }
        CoreInput.Slotted(op, secret = secret)
      } catch (error: Exception) {
        CoreInput.Slotted(op, failure = refused(error))
      }
      try {
        withContext(owner.host) { owner.give(input) }
      } finally {
        input.secret?.fill(0)
      }
    }
  }

  /** Writes [secret] to the empty slot [name] on [slots], answered `filled`. */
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

  /** Removes the slot [name] on [slots], answered `emptied`. */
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

    /** The effects a turn released, behind the byte that says whether more is owed and the instant the core next wakes at. */
    fun effects(reply: ByteArray): List<CoreEffect> =
      Reply.read(reply) { input ->
        input.bool()
        if (input.bool()) input.f64()
        val out = ArrayList<CoreEffect>()
        while (!input.done) out.add(readEffect(input))
        out
      }

    /**
     * The key of the store at [path], read from [slot] before the open reads any byte
     * (docs/spec/storage/cipher.md, Key): a slot that reads empty is filled with a key drawn for it
     * before the store opens. A slot that cannot be read or filled throws its [Slot.Refused],
     * writing nothing.
     */
    fun key(slot: Slot, path: String): ByteArray {
      val name = Native.storeSlot(path)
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
