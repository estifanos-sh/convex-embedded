package dev.convex.embedded.rn

import android.webkit.MimeTypeMap
import com.facebook.react.bridge.ReactContext
import com.facebook.react.modules.blob.BlobModule
import dev.convex.embedded.host.Native as Host
import dev.convex.embedded.platform.NetworkMonitor
import dev.convex.embedded.platform.Owner
import dev.convex.embedded.platform.Platform
import dev.convex.embedded.platform.Slot
import dev.convex.embedded.rn.Native as Library
import dev.convex.embedded.wire.CoreEffect
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.Writer
import dev.convex.embedded.wire.writeInput
import java.io.File
import java.net.URI
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import org.json.JSONObject

/**
 * What the platform performs for the C++ TurboModule (`cpp/ConvexEmbeddedPlatform.h`), which reaches
 * it through the library (`crates/host/src/abi/jni/android.rs`): each store's effects through the
 * Android library's `Platform`, as the library's own stores perform theirs, and the ends only React
 * Native has: the key read before the open, files in the cache directory and React Native's blob
 * module, over the store the library opened under each handle. Each operation that answers ends once
 * through `Library.settle` (a key read through `Library.slotted`) with its `token`, from whichever
 * thread finished.
 */
class ConvexEmbeddedPlatform(private val context: ReactContext) {
  private val stores = ConcurrentHashMap<Long, Store>()
  private val background = Executors.newCachedThreadPool()

  private val files: File by lazy { File(context.cacheDir, "convex-embedded/files").also { it.deleteRecursively() } }

  fun resolve(path: String): String {
    val requested = File(path)
    val resolved = if (requested.isAbsolute) requested else File(
      File(context.filesDir, "convex-embedded"),
      requested.path,
    )
    resolved.parentFile?.let { parent ->
      if (!parent.exists() && !parent.mkdirs()) {
        throw IllegalStateException("Could not create the native storage directory.")
      }
    }
    return resolved.absolutePath
  }

  /**
   * Settles the key of the store at [store] through `Library.slotted`, read from its slot or drawn
   * and filled there before the library reads any byte of the store (docs/spec/storage/cipher.md,
   * Key); the key is wiped once handed over, and a read refused is answered as its typed failure
   * record, which the store's open rejects with.
   */
  fun key(store: String, token: Long) {
    background.execute {
      val key = try {
        Platform.key(Slot(store, context.noBackupFilesDir), store)
      } catch (error: Exception) {
        val code = (error as? Slot.Refused)?.code ?: Slot.STORAGE
        val record = JSONObject().put("code", code).put("message", error.message ?: error.javaClass.simpleName)
        return@execute Library.slotted(token, record.toString(), null)
      }
      try {
        Library.slotted(token, null, key)
      } finally {
        key.fill(0)
      }
    }
  }

  /** The store [handle] opened at [store]: the library's platform performs its effects from here on. */
  fun opened(handle: Long, store: String) {
    stores[handle] = Store(handle, store, Files.open(files), context).also { it.watch() }
  }

  /** The effects of a turn of the store [handle] that the platform performs, read before this returns. */
  fun perform(handle: Long, effects: ByteBuffer) {
    val reply = ByteArray(effects.remaining())
    effects.get(reply)
    stores[handle]?.perform(reply)
  }

  fun closing(handle: Long) {
    stores.remove(handle)?.close()
  }

  fun exportFile(handle: Long, op: Int, size: Long, contentType: String?, token: Long) =
    perform(token) {
      Library.settle(token, true, open(handle).exportFile(op, size, contentType), 0.0)
    }

  fun releaseFile(handle: Long, url: String) {
    stores[handle]?.files?.release(url)
  }

  fun importBlob(
    handle: Long,
    blobId: String,
    offset: Long,
    size: Long,
    op: Int,
    chunk: Int,
    token: Long,
  ) = perform(token) {
    open(handle).importBlob(written(), blobId, offset, size, op, chunk)
    Library.settle(token, true, null, 0.0)
  }

  /** Settles the blob's id and size, a refusal's text with size -1, or neither when absent. */
  fun exportBlob(handle: Long, op: Int, size: Long, token: Long) = perform(token) {
    val store = open(handle)
    if (size > Int.MAX_VALUE) return@perform refuse(token, heapRefusal(size))
    val data = try {
      ByteArray(size.toInt())
    } catch (_: OutOfMemoryError) {
      return@perform refuse(token, heapRefusal(size))
    }
    if (!Library.fileFill(store.handle, op, size, data)) {
      Library.settle(token, true, null, 0.0)
    } else {
      Library.settle(token, true, blobs().store(data), data.size.toDouble())
    }
  }

  /** Removes every slot beside the store at [store], which a reset of that store clears. */
  fun slotClear(store: String, token: Long) = perform(token) {
    Slot(store, context.noBackupFilesDir).clear()
    Library.settle(token, true, null, 0.0)
  }

  /** `VmRSS` and `VmHWM` from `/proc/self/status`, which the kernel reports in kB, in bytes. */
  fun memory(): DoubleArray {
    check(BuildConfig.DIAGNOSTICS) { "memory() is part of the diagnostics build." }
    val status = File("/proc/self/status").readLines()
    fun read(field: String): Double {
      val line = status.firstOrNull { it.startsWith("$field:") }
        ?: throw IllegalStateException("/proc/self/status has no $field")
      return line.substringAfter(':').trim().substringBefore(' ').toDouble() * 1024
    }
    return doubleArrayOf(read("VmRSS"), read("VmHWM"))
  }

  private fun open(handle: Long): Store =
    stores[handle] ?: throw IllegalStateException("Native store is closed.")

  /** Runs `body` on a background thread, ending `token` with its failure if it throws. */
  private fun perform(token: Long, body: () -> Unit) {
    background.execute {
      try {
        body()
      } catch (error: Throwable) {
        fail(token, error.message ?: error.javaClass.simpleName)
      }
    }
  }

  private fun refuse(token: Long, refusal: String) =
    Library.settle(token, true, refusal, -1.0)

  private fun fail(token: Long, message: String) = Library.settle(token, false, message, 0.0)

  /**
   * The text of `limitExceeded` for a file whose bytes the Java heap cannot hold: an allocation
   * that fails leaves the heap as it was, so the refusal writes nothing and the app runs on.
   */
  private fun heapRefusal(size: Long): String =
    "A $size-byte file does not fit the Android Java heap's growth limit of " +
      "${Runtime.getRuntime().maxMemory()} bytes, where React Native holds a Blob's bytes."

  /** React Native's blob module, which holds the bytes of every `Blob` JavaScript sees. */
  private fun blobs(): BlobModule = context.getNativeModule(BlobModule::class.java)
    ?: throw IllegalStateException("React Native's blob module is unavailable.")

  /**
   * The blob module once every call queued on it has run: `new Blob(parts)` writes its bytes by a
   * call it runs later on the native modules thread, which nothing orders before this one.
   */
  private fun written(): BlobModule {
    val settled = CountDownLatch(1)
    context.runOnNativeModulesQueueThread { settled.countDown() }
    settled.await()
    return blobs()
  }

  /**
   * One store the library opened under [handle]: the Android library's `Platform` performs the effects
   * its core asks of Android on the store's own thread, and [files] holds what `getUrl` handed out.
   */
  private class Store(
    override val handle: Long,
    path: String,
    val files: Files,
    context: ReactContext,
  ) : Owner {
    override val executor = Executors.newSingleThreadExecutor { Thread(it, "convex-embedded-platform") }
    override val host = executor.asCoroutineDispatcher()
    override val scope = CoroutineScope(SupervisorJob() + host)
    private val platform = Platform(this, context, Slot(path, context.noBackupFilesDir))
    private val network = NetworkMonitor(context) { online -> executor.execute { give(CoreInput.Network(online)) } }

    override fun give(input: CoreInput): Long {
      val out = Writer()
      writeInput(out, input)
      val bytes = out.finish()
      val buffer = ByteBuffer.allocateDirect(bytes.size).put(bytes)
      try {
        return Host.give(handle, buffer, bytes.size)
      } catch (error: IllegalStateException) {
        return 0L
      } finally {
        if (input is CoreInput.Slotted && input.secret != null) {
          out.wipe()
          bytes.fill(0)
          for (at in bytes.indices) buffer.put(at, 0)
        }
      }
    }

    /** Hands the replication client the device's reachability until [close]. */
    fun watch() = network.start()

    /** Starts each effect of [reply] in order on the store's thread; a seed it carried is wiped once read (docs/spec/sync/keys.yaml, Slot). */
    fun perform(reply: ByteArray) {
      val effects = Platform.effects(reply)
      if (effects.any { it is CoreEffect.Fill }) reply.fill(0)
      executor.execute { for (effect in effects) platform.perform(effect) }
    }

    /**
     * A `file://` URL of the file the transfer `op` reads, whose `size` bytes the store holds, or
     * null when it no longer holds them all.
     */
    fun exportFile(op: Int, size: Long, contentType: String?): String? {
      val file = files.next(contentType)
      return if (Library.exportFile(handle, op, size, file.absolutePath)) file.toURI().toString() else null
    }

    /**
     * Appends the `size` bytes at `offset` of React Native's blob `blobId` to the stage the
     * transfer `op` fills, in pieces of `chunk` bytes (the last one shorter). The blob module
     * answers the whole blob's own array, which the library reads each piece out of once.
     */
    fun importBlob(blobs: BlobModule, blobId: String, offset: Long, size: Long, op: Int, chunk: Int) {
      val data = blobs.resolve(blobId, 0, -1)
      if (data == null || offset < 0 || size < 0 || offset + size > data.size) {
        throw IllegalStateException("The Blob's bytes are no longer held.")
      }
      Library.fileImport(handle, op, data, offset.toInt(), size.toInt(), chunk)
    }

    fun close() {
      network.stop()
      executor.execute {
        platform.close()
        scope.cancel()
      }
      executor.shutdown()
      files.clear()
    }
  }
}

/**
 * The files `getUrl` handed out for one store, in a cache directory of its own. Each lives until
 * the runtime releases its URL (no watch names it, its file was deleted, or the partition moved)
 * or the store closes; a process starts by removing what an earlier one left.
 */
private class Files private constructor(private val directory: File) {
  fun next(contentType: String?): File {
    directory.mkdirs()
    val extension = contentType?.let { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }
    val name = UUID.randomUUID().toString()
    return File(directory, if (extension == null) name else "$name.$extension")
  }

  fun release(url: String) {
    val file = File(URI(url))
    if (file.parentFile == directory) file.delete()
  }

  fun clear() {
    directory.deleteRecursively()
  }

  companion object {
    fun open(root: File): Files = Files(File(root, UUID.randomUUID().toString()))
  }
}
