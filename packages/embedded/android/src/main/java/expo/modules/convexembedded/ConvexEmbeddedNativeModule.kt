package expo.modules.convexembedded

import dev.convex.embedded.mobile.Native
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.jni.NativeArrayBuffer
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.sharedobjects.SharedObject
import android.webkit.MimeTypeMap
import com.facebook.react.bridge.ReactContext
import com.facebook.react.modules.blob.BlobModule
import com.facebook.react.modules.network.OkHttpClientProvider
import java.io.File
import java.nio.ByteBuffer
import java.net.URI
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import okhttp3.Call
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.Response
import okio.BufferedSink

class ConvexEmbeddedNativeModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("ConvexEmbeddedNative")

    Function("bridgeContractId") {
      Native.bridgeContractId()
    }

    Function("wireContractId") {
      Native.wireContractId()
    }

    Function("storageBindingContractId") {
      Native.storageBindingContractId()
    }

    // Diagnostics for the memory reports, outside the package's API: the process's resident set
    // now and at its peak, from /proc/self/status.
    Function("memory") {
      memory()
    }

    AsyncFunction("open") { path: String, selectorKey: String, defaultIdentityKey: String ->
      val context = appContext.reactContext
        ?: throw NativeStoreException("React context is unavailable while opening storage.")
      val requested = File(path)
      val resolved = if (requested.isAbsolute) requested else File(
        File(context.filesDir, "convex-embedded"),
        path,
      )
      resolved.parentFile?.let { parent ->
        if (!parent.exists() && !parent.mkdirs()) {
          throw NativeStoreException("Could not create the native storage directory.")
        }
      }
      val handle = Native.open(
        resolved.absolutePath,
        selectorKey,
        defaultIdentityKey,
      )
      if (handle == 0L) throw NativeStoreException("Rust storage could not open the database.")
      ConvexEmbeddedNativeStore(appContext, handle, Files.open(context.cacheDir))
    }

    AsyncFunction("delete") { path: String ->
      val context = appContext.reactContext
        ?: throw NativeStoreException("React context is unavailable while deleting storage.")
      val requested = File(path)
      val resolved = if (requested.isAbsolute) requested else File(
        File(context.filesDir, "convex-embedded"),
        path,
      )
      Native.delete(resolved.absolutePath)
    }

    Class("Store", ConvexEmbeddedNativeStore::class) {
      // Expo's Android registry refuses a shared object class with no constructor; a store is
      // made only by `open`, so constructing one from JavaScript is refused.
      Constructor { ->
        throw NativeStoreException("A store is opened with open(), not constructed.")
      }
      // A request arrives as a buffer over the bytes JavaScript encoded, which the library copies
      // once into the call it runs.
      AsyncFunction("call") { store: ConvexEmbeddedNativeStore, request: NativeArrayBuffer ->
        store.call(request)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      // A sync-mode call: the library answers it on this thread under the store's lock.
      Function("callSync") { store: ConvexEmbeddedNativeStore, request: NativeArrayBuffer ->
        store.call(request)
      }
      // A frame the socket received, handed to the replication client with no call around it.
      Function("frame") { store: ConvexEmbeddedNativeStore, message: String ->
        store.frame(message)
      }
      Function("clockRead") { store: ConvexEmbeddedNativeStore ->
        store.clockRead()
      }
      AsyncFunction("exportFile") { store: ConvexEmbeddedNativeStore, key: String, contentType: String? ->
        store.exportFile(key, contentType)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      Function("releaseFile") { store: ConvexEmbeddedNativeStore, url: String ->
        store.files.release(url)
      }
      AsyncFunction("importBlob") { store: ConvexEmbeddedNativeStore, blobId: String, offset: Long, size: Long, stage: Long, chunk: Int ->
        store.importBlob(written(), blobId, offset, size, stage, chunk)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      AsyncFunction("exportBlob") { store: ConvexEmbeddedNativeStore, key: String ->
        store.exportBlob(blobs(), key)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      AsyncFunction("upload") { store: ConvexEmbeddedNativeStore, uploadUrl: String, contentType: String?, content: Long, size: Long ->
        store.upload(uploadUrl, contentType, content, size)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      AsyncFunction("download") { store: ConvexEmbeddedNativeStore, url: String, stage: Long, chunk: Int ->
        store.download(url, stage, chunk)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      Function("abortTransfers") { store: ConvexEmbeddedNativeStore ->
        store.abortTransfers()
      }
      AsyncFunction("close") { store: ConvexEmbeddedNativeStore ->
        store.close()
      }.runOnQueue(appContext.backgroundCoroutineScope)
    }
  }

  /** React Native's blob module, which holds the bytes of every `Blob` JavaScript sees. */
  private fun blobs(): BlobModule = context().getNativeModule(BlobModule::class.java)
    ?: throw NativeStoreException("React Native's blob module is unavailable.")

  /**
   * The blob module once every call queued on it has run: `new Blob(parts)` writes its bytes by a
   * call it runs later on the native modules thread, which nothing orders before this module's.
   */
  private fun written(): BlobModule {
    val settled = CountDownLatch(1)
    context().runOnNativeModulesQueueThread { settled.countDown() }
    settled.await()
    return blobs()
  }

  private fun context(): ReactContext = appContext.reactContext as? ReactContext
    ?: throw NativeStoreException("React context is unavailable.")
}

/** `VmRSS` and `VmHWM` from `/proc/self/status`, which the kernel reports in kB, in bytes. */
private fun memory(): Map<String, Any> {
  val status = File("/proc/self/status").readLines()
  fun read(field: String): Double {
    val line = status.firstOrNull { it.startsWith("$field:") }
      ?: throw NativeStoreException("/proc/self/status has no $field")
    return line.substringAfter(':').trim().substringBefore(' ').toDouble() * 1024
  }
  return mapOf("measure" to "VmRSS", "current" to read("VmRSS"), "peak" to read("VmHWM"))
}

class ConvexEmbeddedNativeStore(
  appContext: expo.modules.kotlin.AppContext,
  private var handle: Long,
  val files: Files,
) : SharedObject(appContext) {
  private val calls: MutableSet<Call> = ConcurrentHashMap.newKeySet()

  // The reply crosses to JavaScript as an ArrayBuffer over the direct buffer the library wrote.
  fun call(request: NativeArrayBuffer): NativeArrayBuffer {
    val current = openHandle()
    return NativeArrayBuffer.wrap(Native.call(current, request.toDirectBuffer()))
  }

  fun frame(message: String): Boolean = Native.frame(openHandle(), message)

  fun clockRead(): Double = Native.clockRead(openHandle())

  /** A `file://` URL of the file `key` names, or null when the store holds no bytes for it. */
  fun exportFile(key: String, contentType: String?): String? {
    val file = files.next(contentType)
    return if (Native.exportFile(openHandle(), key, file.absolutePath)) file.toURI().toString() else null
  }

  /**
   * Appends the `size` bytes at `offset` of React Native's blob `blobId` to the store's stage
   * `stage`, each piece of `chunk` bytes (the last one shorter) resolved from `blobs` alone.
   */
  fun importBlob(blobs: BlobModule, blobId: String, offset: Long, size: Long, stage: Long, chunk: Int) {
    val handle = openHandle()
    val piece = ByteBuffer.allocateDirect(chunk)
    var at = 0L
    while (at < size) {
      val length = minOf(chunk.toLong(), size - at).toInt()
      val bytes = blobs.resolve(blobId, (offset + at).toInt(), length)
      if (bytes == null || bytes.size != length) {
        throw NativeStoreException("The Blob's bytes are no longer held.")
      }
      piece.clear()
      piece.put(bytes)
      Native.fileAppend(handle, stage, piece, length)
      at += length
    }
  }

  /**
   * Hands React Native's blob module the bytes of the file `key` names, answering the blob's id
   * and size, or null when the store holds no bytes for it. The module keeps a Blob's bytes as one
   * array on the heap, so they are read whole, once, from a file written for it and removed.
   */
  fun exportBlob(blobs: BlobModule, key: String): Map<String, Any>? {
    val file = files.next(null)
    if (!Native.exportFile(openHandle(), key, file.absolutePath)) return null
    try {
      val data = file.readBytes()
      return mapOf("blobId" to blobs.store(data), "size" to data.size)
    } finally {
      file.delete()
    }
  }

  /**
   * POSTs the `size` bytes of the store's content `content` to `uploadUrl`, read a chunk at a time
   * as OkHttp writes the body, and answers the response's status and body.
   */
  fun upload(uploadUrl: String, contentType: String?, content: Long, size: Long): Map<String, Any> {
    val handle = openHandle()
    val type = contentType?.toMediaTypeOrNull()
    val body = object : RequestBody() {
      override fun contentType() = type

      override fun contentLength() = size

      // OkHttp writes a body again on a retry or a redirect, so each write starts at chunk 0.
      // The chunks are read into one buffer the write refills, which the library replaces only
      // for a chunk longer than it holds.
      override fun writeTo(sink: BufferedSink) {
        var index = 0
        var buffer: ByteBuffer? = null
        while (true) {
          val chunk = Native.fileChunk(handle, content, index, buffer) ?: return
          sink.write(chunk)
          buffer = chunk
          index += 1
        }
      }
    }
    return transfer(Request.Builder().url(uploadUrl).post(body).build()) { response ->
      mapOf("status" to response.code, "body" to (response.body?.string() ?: ""))
    }
  }

  /**
   * GETs `url` and appends its body to the store's stage `stage` in pieces of exactly `chunk`
   * bytes, the last one shorter, answering the response's status; a body that is not the file (a
   * failure's) is left unread.
   */
  fun download(url: String, stage: Long, chunk: Int): Int {
    val handle = openHandle()
    return transfer(Request.Builder().url(url).build()) { response ->
      val source = response.body?.source()
      if (response.isSuccessful && source != null) {
        // One buffer the pieces are read into in turn, each filled to `chunk` but the last.
        val piece = ByteBuffer.allocateDirect(chunk)
        while (true) {
          piece.clear()
          while (piece.hasRemaining() && source.read(piece) != -1) {}
          val length = piece.position()
          if (length == 0) break
          Native.fileAppend(handle, stage, piece, length)
          if (length < chunk) break
        }
      }
      response.code
    }
  }

  /** Cancels every upload and download in flight: the replication client they serve stopped. */
  fun abortTransfers() {
    for (call in calls) call.cancel()
  }

  private fun <T> transfer(request: Request, read: (Response) -> T): T {
    val call = OkHttpClientProvider.getOkHttpClient().newCall(request)
    calls.add(call)
    try {
      return call.execute().use(read)
    } finally {
      calls.remove(call)
    }
  }

  @Synchronized
  fun close() {
    val current = handle
    if (current == 0L) return
    handle = 0
    abortTransfers()
    files.clear()
    Native.close(current)
  }

  override fun sharedObjectDidRelease() {
    close()
  }

  @Synchronized
  private fun openHandle(): Long {
    if (handle == 0L) throw NativeStoreException("Native store is closed.")
    return handle
  }
}

/**
 * The files `getUrl` handed out for one store, in a cache directory of its own. Each lives until
 * the runtime releases its URL (no watch names it, its file was deleted, or the partition moved)
 * or the store closes; a process starts by removing what an earlier one left.
 */
class Files private constructor(private val directory: File) {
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
    private var swept = false

    @Synchronized
    fun open(cache: File): Files {
      val root = File(cache, "convex-embedded/files")
      if (!swept) {
        root.deleteRecursively()
        swept = true
      }
      return Files(File(root, UUID.randomUUID().toString()))
    }
  }
}

private class NativeStoreException(message: String) : CodedException(message)
