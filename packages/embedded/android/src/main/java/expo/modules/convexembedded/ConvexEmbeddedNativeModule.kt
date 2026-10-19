package expo.modules.convexembedded

import dev.convex.embedded.mobile.Jsi
import dev.convex.embedded.mobile.Native
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.jni.JavaScriptObject
import expo.modules.kotlin.Promise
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
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock
import okhttp3.Call
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.BufferedSink

/** The global the host functions pass through, for the moment the module takes them back. */
private const val JSI = "__convexEmbeddedJsi"

/** The host functions `Jsi.install` makes (`cpp/ConvexEmbeddedRows.cpp`, `ConvexEmbeddedCalls.cpp`). */
private val INSTALLED = listOf("docs", "call", "callSync")

class ConvexEmbeddedNativeModule : Module() {
  private val hold = Hold()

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

    // The module's JSI host functions: sets on `target` `docs`, which builds a page's documents
    // in the runtime (`src/expo/decoder.ts`), and `call` and `callSync`, the store's calls
    // (`src/expo/store.ts`). The module hands C++ no JSI object and returns none to JavaScript,
    // so they pass through a global.
    Function("install") { target: JavaScriptObject ->
      val runtime = context().javaScriptContextHolder?.get()?.takeIf { it != 0L }
        ?: throw NativeStoreException("The JavaScript runtime is gone.")
      Jsi.install(runtime, JSI)
      val global = appContext.runtime.jsiContext.global()
      val installed = global.getProperty(JSI)
      global.setProperty(JSI, null)
      if (!installed.isObject()) throw NativeStoreException("The host functions were not installed.")
      val functions = installed.getObject()
      for (name in INSTALLED) {
        if (functions.hasProperty(name)) target.setProperty(name, functions.getProperty(name))
      }
    }

    // Diagnostics for the memory reports, outside the package's API: the process's resident set
    // now and at its peak, from /proc/self/status.
    Function("memory") {
      memory()
    }

    // Diagnostics for the reconnect check, in the diagnostics build alone: while held, no socket
    // hands the replication client a frame, so its reader stops as it does behind a slow client.
    if (BuildConfig.DIAGNOSTICS) {
      Function("hold") {
        hold.close()
      }

      Function("release") {
        hold.open()
      }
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
      Function("handle") { store: ConvexEmbeddedNativeStore ->
        store.openHandle()
      }
      // The replication client's socket, owned here so its frames reach the client with no
      // JavaScript between: each is read only once the client took the one before it.
      AsyncFunction("socketOpen") { store: ConvexEmbeddedNativeStore, id: Long, url: String, headers: Map<String, String>, promise: Promise ->
        store.sockets.open(id, url, headers, {
          if (BuildConfig.DIAGNOSTICS) hold.pass()
          store.frame(id, it)
        }, promise)
      }
      AsyncFunction("socketGone") { store: ConvexEmbeddedNativeStore, id: Long, promise: Promise ->
        store.sockets.gone(id, promise)
      }
      Function("socketSend") { store: ConvexEmbeddedNativeStore, id: Long, message: String ->
        store.sockets.send(id, message)
      }
      Function("socketClose") { store: ConvexEmbeddedNativeStore, id: Long, code: Int, reason: String ->
        store.sockets.close(id, code, reason)
      }
      Function("clockRead") { store: ConvexEmbeddedNativeStore ->
        store.clockRead()
      }
      AsyncFunction("exportFile") { store: ConvexEmbeddedNativeStore, key: String, op: Int, size: Long, contentType: String? ->
        store.exportFile(key, op, size, contentType)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      Function("releaseFile") { store: ConvexEmbeddedNativeStore, url: String ->
        store.files.release(url)
      }
      AsyncFunction("importBlob") { store: ConvexEmbeddedNativeStore, blobId: String, offset: Long, size: Long, op: Int, chunk: Int ->
        store.importBlob(written(), blobId, offset, size, op, chunk)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      AsyncFunction("exportBlob") { store: ConvexEmbeddedNativeStore, key: String, op: Int, size: Long ->
        store.exportBlob(blobs(), key, op, size)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      AsyncFunction("upload") { store: ConvexEmbeddedNativeStore, uploadUrl: String, contentType: String?, op: Int, size: Long ->
        store.upload(uploadUrl, contentType, op, size)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      AsyncFunction("download") { store: ConvexEmbeddedNativeStore, url: String, op: Int, chunk: Int ->
        store.download(url, op, chunk)
      }.runOnQueue(appContext.backgroundCoroutineScope)
      Function("abortDownloads") { store: ConvexEmbeddedNativeStore ->
        store.abortDownloads()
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
  private val downloads: MutableSet<Call> = ConcurrentHashMap.newKeySet()
  val sockets = Sockets()

  /**
   * Hands the replication driver one frame of `socket`, waiting until it took it on its credit;
   * whether it still reads. Only a socket's reader thread calls it.
   */
  fun frame(socket: Long, message: String): Boolean = Native.frame(openHandle(), socket, message)

  fun clockRead(): Double = Native.clockRead(openHandle())

  /**
   * A `file://` URL of the file `key` names, whose `size` bytes the transfer `op` reads, or null
   * when the store no longer holds them all.
   */
  fun exportFile(key: String, op: Int, size: Long, contentType: String?): String? {
    val file = files.next(contentType)
    return if (Native.exportFile(openHandle(), op, size, file.absolutePath)) file.toURI().toString() else null
  }

  /**
   * Appends the `size` bytes at `offset` of React Native's blob `blobId` to the stage the
   * transfer `op` fills, in pieces of `chunk` bytes (the last one shorter). The blob module answers the whole
   * blob's own array, which the library reads each piece out of once.
   */
  fun importBlob(blobs: BlobModule, blobId: String, offset: Long, size: Long, op: Int, chunk: Int) {
    val handle = openHandle()
    val data = blobs.resolve(blobId, 0, -1)
    if (data == null || offset < 0 || size < 0 || offset + size > data.size) {
      throw NativeStoreException("The Blob's bytes are no longer held.")
    }
    Native.fileImport(handle, op, data, offset.toInt(), size.toInt(), chunk)
  }

  /**
   * Hands React Native's blob module the `size` bytes the transfer `op` reads, the file `key`
   * names, answering the blob's id and size, or null when the store no longer holds them all. The module keeps a Blob's bytes as one
   * array on the heap, so the library reads them into one array of their size, a chunk at a time;
   * a file whose array the heap cannot hold answers the refusal's text as `refused`.
   */
  fun exportBlob(blobs: BlobModule, key: String, op: Int, size: Long): Map<String, Any>? {
    val handle = openHandle()
    if (size > Int.MAX_VALUE) return mapOf("refused" to heapRefusal(size))
    val data = try {
      ByteArray(size.toInt())
    } catch (_: OutOfMemoryError) {
      return mapOf("refused" to heapRefusal(size))
    }
    if (!Native.fileFill(handle, op, size, data)) return null
    return mapOf("blobId" to blobs.store(data), "size" to data.size)
  }

  /**
   * The text of `limitExceeded` for a file whose bytes the Java heap cannot hold: an allocation
   * that fails leaves the heap as it was, so the refusal writes nothing and the app runs on.
   */
  private fun heapRefusal(size: Long): String =
    "A $size-byte file does not fit the Android Java heap's growth limit of " +
      "${Runtime.getRuntime().maxMemory()} bytes, where React Native holds a Blob's bytes."

  /**
   * POSTs the `size` bytes the POST `op` sends to `uploadUrl`, read a chunk at a time as OkHttp
   * writes the body, and answers the response's status and body. Nothing but its answer ends it:
   * the core keeps that answer across its replication client's end.
   */
  fun upload(uploadUrl: String, contentType: String?, op: Int, size: Long): Map<String, Any> {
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
          val chunk = Native.transferChunk(handle, op, index, buffer) ?: return
          sink.write(chunk)
          buffer = chunk
          index += 1
        }
      }
    }
    val request = Request.Builder().url(uploadUrl).post(body).build()
    return OkHttpClientProvider.getOkHttpClient().newCall(request).execute().use { response ->
      mapOf("status" to response.code, "body" to (response.body?.string() ?: ""))
    }
  }

  /**
   * GETs `url` and appends its body to the stage the read `op` fills in pieces of exactly `chunk`
   * bytes, the last one shorter, answering the response's status; a body that is not the file (a
   * failure's) is left unread.
   */
  fun download(url: String, op: Int, chunk: Int): Int {
    val handle = openHandle()
    val call = OkHttpClientProvider.getOkHttpClient().newCall(Request.Builder().url(url).build())
    downloads.add(call)
    try {
      return call.execute().use { response ->
        val source = response.body?.source()
        if (response.isSuccessful && source != null) {
          // One buffer the pieces are read into in turn, each filled to `chunk` but the last.
          val piece = ByteBuffer.allocateDirect(chunk)
          while (true) {
            piece.clear()
            while (piece.hasRemaining() && source.read(piece) != -1) {}
            val length = piece.position()
            if (length == 0) break
            Native.transferAppend(handle, op, piece, length)
            if (length < chunk) break
          }
        }
        response.code
      }
    } finally {
      downloads.remove(call)
    }
  }

  /**
   * Cancels every download in flight: the socket they rode beside went, or the store closed. An
   * upload ends by its answer alone.
   */
  fun abortDownloads() {
    for (call in downloads) call.cancel()
  }

  @Synchronized
  fun close() {
    val current = handle
    if (current == 0L) return
    handle = 0
    abortDownloads()
    sockets.closeAll()
    files.clear()
    Native.close(current)
  }

  override fun sharedObjectDidRelease() {
    close()
  }

  @Synchronized
  fun openHandle(): Long {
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

/** The replication client's sockets, by the id the JavaScript host gave each. */
/** A gate the diagnostics close to keep every socket's reader waiting before it hands a frame on. */
private class Hold {
  private val lock = ReentrantLock()
  private val opened = lock.newCondition()
  private var closed = false

  fun close() = lock.withLock { closed = true }

  fun open() = lock.withLock {
    closed = false
    opened.signalAll()
  }

  fun pass() = lock.withLock {
    while (closed) opened.await()
  }
}

class Sockets {
  private val open = ConcurrentHashMap<Long, Socket>()

  fun open(id: Long, url: String, headers: Map<String, String>, frame: (String) -> Boolean, promise: Promise) {
    val request = Request.Builder().url(url)
    for ((name, value) in headers) request.header(name, value)
    val socket = Socket(frame, promise)
    socket.ended = { open.remove(id, socket) }
    open[id] = socket
    socket.start(request.build())
  }

  fun gone(id: Long, promise: Promise) {
    val socket = open[id] ?: return promise.resolve("websocket closed")
    socket.whenGone(promise)
  }

  fun send(id: Long, message: String) {
    val socket = open[id] ?: throw NativeStoreException("websocket is not connected")
    socket.send(message)
  }

  fun close(id: Long, code: Int, reason: String) {
    open.remove(id)?.close(code, reason)
  }

  fun closeAll() {
    for (id in open.keys.toList()) open.remove(id)?.close(1001, "the store closed")
  }
}

/**
 * One OkHttp WebSocket on React Native's own client. OkHttp hands each message to `onMessage` on
 * its reader thread and reads the next frame only once `onMessage` returns, so blocking it until
 * the replication client takes the frame leaves the rest in the TCP connection and the server's
 * send blocks, rather than frames queueing here. Measured (2026-10-10, 100 MB offered, OkHttp
 * 4.12): with `onMessage` held, the reader takes nothing past its own frame and the kernel's
 * buffer. Holding the reader also holds OkHttp's automatic pong, which the server's 120 s
 * timeout bounds; that ends in a reconnect.
 */
private class Socket(private val frame: (String) -> Boolean, private var opened: Promise?) : WebSocketListener() {
  private var socket: WebSocket? = null
  private var reason: String? = null
  private var waiting: Promise? = null
  var ended: (() -> Unit)? = null

  fun start(request: Request) {
    socket = OkHttpClientProvider.getOkHttpClient().newWebSocket(request, this)
  }

  override fun onOpen(webSocket: WebSocket, response: Response) {
    val promise = synchronized(this) { opened.also { opened = null } }
    promise?.resolve()
  }

  override fun onMessage(webSocket: WebSocket, text: String) {
    val taken = try {
      frame(text)
    } catch (error: Exception) {
      socket?.close(1011, null)
      finish("websocket error: ${error.message ?: error.javaClass.simpleName}")
      return
    }
    if (!taken) close(1000, ACTOR_ENDED)
  }

  override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
    webSocket.close(code, null)
    finish(reason.ifEmpty { "websocket closed with code $code" })
  }

  override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
    finish(reason.ifEmpty { "websocket closed with code $code" })
  }

  override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
    finish("websocket error: ${t.message ?: t.javaClass.simpleName}")
  }

  fun send(message: String) {
    if (socket?.send(message) != true) finish("websocket is not connected")
  }

  fun close(code: Int, reason: String) {
    socket?.close(code, reason)
    finish(reason.ifEmpty { "websocket closed with code $code" })
  }

  fun whenGone(promise: Promise) {
    val ended = synchronized(this) { reason ?: run { waiting = promise; null } }
    if (ended != null) promise.resolve(ended)
  }

  /** Ends the socket once: a connect still pending fails with `text`, a waiting host hears it. */
  private fun finish(text: String) {
    val (pending, gone) = synchronized(this) {
      if (reason != null) return
      reason = text
      val settled = opened to waiting
      opened = null
      waiting = null
      settled
    }
    pending?.reject(NativeStoreException(text))
    gone?.resolve(text)
    ended?.invoke()
    ended = null
  }

  private companion object {
    const val ACTOR_ENDED = "the replication actor ended"
  }
}

private class NativeStoreException(message: String) : CodedException(message)
