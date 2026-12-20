package sh.estifanos.convex.embedded.rn

import android.content.ComponentCallbacks2
import android.content.res.Configuration
import android.webkit.MimeTypeMap
import com.facebook.react.bridge.ReactContext
import com.facebook.react.modules.blob.BlobModule
import sh.estifanos.convex.embedded.EmbeddedStore
import sh.estifanos.convex.embedded.host.Native as Host
import sh.estifanos.convex.embedded.platform.NetworkMonitor
import sh.estifanos.convex.embedded.platform.Owner
import sh.estifanos.convex.embedded.platform.Platform
import sh.estifanos.convex.embedded.platform.Slot
import sh.estifanos.convex.embedded.rn.Native as Library
import sh.estifanos.convex.embedded.wire.CoreEffect
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.Writer
import sh.estifanos.convex.embedded.wire.writeInput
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

/// docs/spec/runtime/native.yaml, Platform, Once, Answered; docs/spec/runtime/host.yaml, Attached
class ConvexEmbeddedPlatform(private val context: ReactContext) {
  private val stores = ConcurrentHashMap<Long, Store>()
  private val background = Executors.newCachedThreadPool()

  private val files: File by lazy { File(context.cacheDir, "convex-embedded/files").also { it.deleteRecursively() } }

  /// docs/spec/runtime/host.yaml, Selected
  private val directory: File get() = File(context.filesDir, "convex-embedded")

  fun resolve(path: String): String {
    val requested = File(path)
    val resolved = if (requested.isAbsolute) requested else File(directory, requested.path)
    resolved.parentFile?.let { parent ->
      if (!parent.exists() && !parent.mkdirs()) {
        throw IllegalStateException("Could not create the native storage directory.")
      }
    }
    return resolved.absolutePath
  }

  /// docs/spec/storage/cipher.md, Key; docs/spec/runtime/native.yaml, Failure, Unbacked, Pooled; docs/spec/runtime/host.yaml, Wiped
  fun key(store: String, token: Long) {
    background.execute {
      val key = try {
        Platform.key(Slot(store, context.noBackupFilesDir), EmbeddedStore.named(File(store), directory))
      } catch (error: Exception) {
        val code = (error as? Slot.Refused)?.code ?: Slot.STORAGE
        return@execute Library.slotted(
          token, failed(code, error.message ?: error.javaClass.simpleName), null)
      }
      try {
        Library.slotted(token, null, key)
      } finally {
        key.fill(0)
      }
    }
  }

  /// docs/spec/runtime/native.yaml, Platform
  fun opened(handle: Long, store: String) {
    stores[handle] = Store(store, Files.open(files), context, handle).also { it.watch() }
  }

  /// docs/spec/runtime/native.yaml, Turn; docs/spec/runtime/host.yaml, Direct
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

  /// docs/spec/runtime/native.yaml, Answered, Copied; docs/spec/files/reads.yaml, Heap
  fun exportBlob(handle: Long, op: Int, size: Long, token: Long) = perform(token) {
    val store = open(handle)
    if (size > Int.MAX_VALUE) return@perform refuse(token, heapRefusal(size))
    val data = try {
      ByteArray(size.toInt())
    } catch (_: OutOfMemoryError) {
      return@perform refuse(token, heapRefusal(size))
    }
    if (!bridged { Library.fileFill(store.handle, op, size, data) }) {
      Library.settle(token, true, null, 0.0)
    } else {
      Library.settle(token, true, blobs().store(data), data.size.toDouble())
    }
  }

  /// docs/spec/runtime/native.yaml, Cleared, Unbacked
  fun slotClear(store: String, token: Long) = perform(token) {
    Slot(store, context.noBackupFilesDir).clear()
    Library.settle(token, true, null, 0.0)
  }

  /// docs/spec/runtime/native.yaml, Resident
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

  /// docs/spec/runtime/native.yaml, Pooled, Once, Failure
  private fun perform(token: Long, body: () -> Unit) {
    background.execute {
      try {
        body()
      } catch (error: BridgedFailure) {
        Library.settle(token, false, error.payload, 0.0)
      } catch (error: Throwable) {
        fail(token, error.message ?: error.javaClass.simpleName)
      }
    }
  }

  private fun refuse(token: Long, refusal: String) =
    Library.settle(token, true, refusal, -1.0)

  private fun fail(token: Long, message: String) =
    Library.settle(token, false, failed("EMBEDDED_RUNTIME", message), 0.0)

  /// docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/calls.yaml, Coded
  private fun failed(code: String, message: String): String =
    Library.failure(code, message) ?: message

  /// docs/spec/files/reads.yaml, Heap; docs/spec/runtime/native.yaml, Failure
  private fun heapRefusal(size: Long): String =
    "A $size-byte file does not fit the Android Java heap's growth limit of " +
      "${Runtime.getRuntime().maxMemory()} bytes, where React Native holds a Blob's bytes."

  /// docs/spec/runtime/native.yaml, Resolved
  private fun blobs(): BlobModule = context.getNativeModule(BlobModule::class.java)
    ?: throw IllegalStateException("React Native's blob module is unavailable.")

  /// docs/spec/runtime/native.yaml, Resolved
  private fun written(): BlobModule {
    val settled = CountDownLatch(1)
    context.runOnNativeModulesQueueThread { settled.countDown() }
    settled.await()
    return blobs()
  }

  /// docs/spec/runtime/native.yaml, Platform, Closed; docs/spec/runtime/kotlin.yaml, Serial
  private class Store(
    path: String,
    val files: Files,
    private val context: ReactContext,
    handle: Long,
  ) : Owner {
    /// docs/spec/runtime/native.yaml, Closed
    private sealed interface State {
      data class Open(val handle: Long) : State

      data object Closed : State
    }

    @Volatile private var state: State = State.Open(handle)

    /// docs/spec/runtime/native.yaml, Closed
    override val handle: Long
      get() = (state as? State.Open)?.handle
        ?: throw IllegalStateException("Native store is closed.")

    override val executor = Executors.newSingleThreadExecutor { Thread(it, "convex-embedded-platform") }
    override val host = executor.asCoroutineDispatcher()
    override val scope = CoroutineScope(SupervisorJob() + host)
    private val platform = Platform(this, context, Slot(path, context.noBackupFilesDir))
    private val network = NetworkMonitor(context) { online -> executor.execute { give(CoreInput.Network(online)) } }

    /// docs/spec/search/vector.yaml, Pressure
    private val pressure = object : ComponentCallbacks2 {
      @Suppress("DEPRECATION")
      override fun onTrimMemory(level: Int) {
        if (level != ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN && level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) pressed()
      }

      override fun onConfigurationChanged(newConfig: Configuration) = Unit

      @Deprecated("Deprecated in Java")
      override fun onLowMemory() = pressed()

      private fun pressed() = executor.execute { give(CoreInput.Pressed) }
    }

    override fun give(input: CoreInput): Long {
      val out = Writer()
      writeInput(out, input)
      val bytes = out.finish()
      val buffer = ByteBuffer.allocateDirect(bytes.size).put(bytes)
      try {
        return Host.give(handle, buffer, bytes.size)
      } finally {
        if (input is CoreInput.Slotted && input.secret != null) {
          out.wipe()
          bytes.fill(0)
          for (at in bytes.indices) buffer.put(at, 0)
        }
      }
    }

    /// docs/spec/runtime/native.yaml, Platform; docs/spec/runtime/kotlin.yaml, Reachable
    fun watch() {
      network.start()
      context.registerComponentCallbacks(pressure)
    }

    /// docs/spec/runtime/native.yaml, Turn; docs/spec/runtime/host.yaml, Wiped; docs/spec/sync/keys.yaml, Slot
    fun perform(reply: ByteArray) {
      val effects = Platform.effects(reply)
      if (effects.any { it is CoreEffect.Fill }) reply.fill(0)
      executor.execute { for (effect in effects) platform.perform(effect) }
    }

    /// docs/spec/runtime/native.yaml, Copied; docs/spec/runtime/host.yaml, Chunked
    fun exportFile(op: Int, size: Long, contentType: String?): String? {
      val file = files.next(contentType)
      return if (bridged { Library.exportFile(handle, op, size, file.absolutePath) }) file.toURI().toString() else null
    }

    /// docs/spec/runtime/native.yaml, Resolved; docs/spec/runtime/host.yaml, Chunked
    fun importBlob(blobs: BlobModule, blobId: String, offset: Long, size: Long, op: Int, chunk: Int) {
      val data = blobs.resolve(blobId, 0, -1)
      if (data == null || offset < 0 || size < 0 || offset + size > data.size) {
        throw IllegalStateException("The Blob's bytes are no longer held.")
      }
      bridged { Library.fileImport(handle, op, data, offset.toInt(), size.toInt(), chunk) }
    }

    /// docs/spec/runtime/native.yaml, Closed
    fun close() {
      state = State.Closed
      network.stop()
      context.unregisterComponentCallbacks(pressure)
      executor.execute {
        platform.close()
        scope.cancel()
      }
      executor.shutdown()
      files.clear()
    }
  }
}

/// docs/spec/runtime/native.yaml, Copied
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

/// docs/spec/runtime/native.yaml, Failure
private class BridgedFailure(val payload: String) : RuntimeException(payload)

/// docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/host.yaml, Thrown
private inline fun <T> bridged(body: () -> T): T = try {
  body()
} catch (error: IllegalStateException) {
  val payload = error.message
  if (payload != null) throw BridgedFailure(payload)
  throw error
}
