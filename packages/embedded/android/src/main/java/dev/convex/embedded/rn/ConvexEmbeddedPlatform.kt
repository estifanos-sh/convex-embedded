package dev.convex.embedded.rn

import android.net.ConnectivityManager
import android.net.Network
import android.webkit.MimeTypeMap
import com.facebook.react.bridge.ReactContext
import com.facebook.react.modules.blob.BlobModule
import com.facebook.react.modules.network.OkHttpClientProvider
import dev.convex.embedded.mobile.Native as Library
import java.io.File
import java.net.URI
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock
import okhttp3.Call
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.BufferedSink

private fun ByteArray.text() = String(this, Charsets.UTF_8)

private fun String.utf8() = toByteArray(Charsets.UTF_8)

/**
 * What the platform performs for the C++ TurboModule (`cpp/ConvexEmbeddedPlatform.h`): sockets,
 * transfers and an action's fetch on React Native's own OkHttp client, files in the cache
 * directory and React Native's blob module, over the store the library opened under each handle.
 * Each operation that answers ends once through `Native.settle` (a fetch through `Native.fetched`)
 * with its `token`, from whichever thread finished.
 */
class ConvexEmbeddedPlatform(private val context: ReactContext) {
  private val stores = ConcurrentHashMap<Long, Store>()
  private val background = Executors.newCachedThreadPool()
  private val gate = Hold()

  fun resolve(path: ByteArray): ByteArray {
    val requested = File(path.text())
    val resolved = if (requested.isAbsolute) requested else File(
      File(context.filesDir, "convex-embedded"),
      requested.path,
    )
    resolved.parentFile?.let { parent ->
      if (!parent.exists() && !parent.mkdirs()) {
        throw IllegalStateException("Could not create the native storage directory.")
      }
    }
    return resolved.absolutePath.utf8()
  }

  /**
   * The ICU data the library carries as an uncompressed asset: the application's package file, and
   * the range of it the asset is, which the module places beside a device pack.
   */
  fun icu(): ByteArray {
    val asset = try {
      context.assets.openFd("icu.dat")
    } catch (error: java.io.FileNotFoundException) {
      throw IllegalStateException(
        "icu.dat is missing or compressed in the APK: add androidResources { noCompress += \"dat\" } to the application.",
        error,
      )
    }
    return asset.use { "${context.packageCodePath}\n${it.startOffset}\n${it.length}".utf8() }
  }

  fun opened(handle: Long) {
    val connectivity = context.getSystemService(ConnectivityManager::class.java)
    stores[handle] = Store(handle, Files.open(context.cacheDir), connectivity).also { it.watch() }
  }

  fun closing(handle: Long) {
    stores.remove(handle)?.close()
  }

  fun socketOpen(
    handle: Long,
    id: Int,
    url: ByteArray,
    names: Array<ByteArray>,
    values: Array<ByteArray>,
    token: Long,
  ) {
    val store = stores[handle] ?: return fail(token, "Native store is closed.")
    val request = Request.Builder().url(url.text())
    for (index in names.indices) request.header(names[index].text(), values[index].text())
    store.sockets.open(id, request.build(), token, {
      if (BuildConfig.DIAGNOSTICS) gate.pass()
      store.frame(id, it)
    })
  }

  fun socketGone(handle: Long, id: Int, token: Long) {
    val store = stores[handle] ?: return settle(token, "Native store is closed.")
    store.sockets.gone(id, token)
  }

  fun socketSend(handle: Long, id: Int, message: ByteArray) {
    stores[handle]?.sockets?.send(id, message.text())
  }

  fun socketClose(handle: Long, id: Int, code: Int, reason: ByteArray) {
    stores[handle]?.sockets?.close(id, code, reason.text())
  }

  fun exportFile(
    handle: Long,
    key: ByteArray,
    op: Int,
    size: Long,
    contentType: ByteArray?,
    token: Long,
  ) = perform(token) {
    val store = open(handle)
    val url = store.exportFile(op, size, contentType?.text())
    Native.settle(token, true, url?.utf8(), 0.0)
  }

  fun releaseFile(handle: Long, url: ByteArray) {
    stores[handle]?.files?.release(url.text())
  }

  fun importBlob(
    handle: Long,
    blobId: ByteArray,
    offset: Long,
    size: Long,
    op: Int,
    chunk: Int,
    token: Long,
  ) = perform(token) {
    open(handle).importBlob(written(), blobId.text(), offset, size, op, chunk)
    Native.settle(token, true, null, 0.0)
  }

  /** Settles the blob's id and size, a refusal's text with size -1, or neither when absent. */
  fun exportBlob(handle: Long, key: ByteArray, op: Int, size: Long, token: Long) = perform(token) {
    val store = open(handle)
    if (size > Int.MAX_VALUE) return@perform refuse(token, heapRefusal(size))
    val data = try {
      ByteArray(size.toInt())
    } catch (_: OutOfMemoryError) {
      return@perform refuse(token, heapRefusal(size))
    }
    if (!Library.fileFill(store.handle, op, size, data)) {
      Native.settle(token, true, null, 0.0)
    } else {
      Native.settle(token, true, blobs().store(data).utf8(), data.size.toDouble())
    }
  }

  fun upload(
    handle: Long,
    url: ByteArray,
    contentType: ByteArray?,
    op: Int,
    size: Long,
    token: Long,
  ) = perform(token) {
    val (status, body) = open(handle).upload(url.text(), contentType?.text(), op, size)
    Native.settle(token, true, body.utf8(), status.toDouble())
  }

  fun download(handle: Long, url: ByteArray, op: Int, chunk: Int, token: Long) = perform(token) {
    Native.settle(token, true, null, open(handle).download(url.text(), op, chunk).toDouble())
  }

  fun abortDownloads(handle: Long) {
    stores[handle]?.abortDownloads()
  }

  /**
   * An action's fetch on React Native's client with redirects not followed: the action's `fetch`
   * follows them itself, as Convex's runtime does.
   */
  fun fetch(
    method: ByteArray,
    url: ByteArray,
    names: Array<ByteArray>,
    values: Array<ByteArray>,
    body: ByteArray?,
    token: Long,
  ) {
    background.execute {
      try {
        val request = Request.Builder().url(url.text())
        for (index in names.indices) request.addHeader(names[index].text(), values[index].text())
        val verb = method.text()
        // OkHttp refuses a POST with no body where fetch sends an empty one.
        val payload = body ?: if (verb == "GET" || verb == "HEAD") null else ByteArray(0)
        request.method(verb, payload?.toRequestBody())
        val client = OkHttpClientProvider.getOkHttpClient().newBuilder()
          .followRedirects(false)
          .followSslRedirects(false)
          .build()
        client.newCall(request.build()).execute().use { response ->
          val headers = response.headers
          Native.fetched(
            token,
            null,
            response.code,
            response.message.utf8(),
            Array(headers.size) { headers.name(it).utf8() },
            Array(headers.size) { headers.value(it).utf8() },
            response.body?.bytes() ?: ByteArray(0),
            response.request.url.toString().utf8(),
          )
        }
      } catch (error: Throwable) {
        val message = (error.message ?: error.javaClass.simpleName).utf8()
        Native.fetched(token, message, 0, ByteArray(0), emptyArray(), emptyArray(), ByteArray(0), ByteArray(0))
      }
    }
  }

  /** `VmRSS` and `VmHWM` from `/proc/self/status`, which the kernel reports in kB, in bytes. */
  fun memory(): DoubleArray {
    val status = File("/proc/self/status").readLines()
    fun read(field: String): Double {
      val line = status.firstOrNull { it.startsWith("$field:") }
        ?: throw IllegalStateException("/proc/self/status has no $field")
      return line.substringAfter(':').trim().substringBefore(' ').toDouble() * 1024
    }
    return doubleArrayOf(read("VmRSS"), read("VmHWM"))
  }

  /** Diagnostics build: while held, no socket hands the replication client a frame. */
  fun hold(closed: Boolean) {
    if (closed) gate.close() else gate.open()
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
    Native.settle(token, true, refusal.utf8(), -1.0)

  private fun fail(token: Long, message: String) = Native.settle(token, false, message.utf8(), 0.0)

  private fun settle(token: Long, text: String) = Native.settle(token, true, text.utf8(), 0.0)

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

  private class Store(val handle: Long, val files: Files, private val connectivity: ConnectivityManager) {
    private val downloads: MutableSet<Call> = ConcurrentHashMap.newKeySet()
    val sockets = Sockets()

    /**
     * The device's reachability, which the replication client follows: while the network is down
     * its core lets go of the socket and holds its reconnect clock.
     */
    private val reachability = object : ConnectivityManager.NetworkCallback() {
      private var current: Network? = null

      @Synchronized
      override fun onAvailable(network: Network) {
        current = network
        Library.network(handle, true)
      }

      // Switching networks reports the new default available before the old one lost.
      @Synchronized
      override fun onLost(network: Network) {
        if (current != network) return
        current = null
        Library.network(handle, false)
      }
    }

    fun watch() = connectivity.registerDefaultNetworkCallback(reachability)

    /**
     * Hands the replication driver one frame of `socket`, waiting until it took it on its credit;
     * whether it still reads. Only a socket's reader thread calls it.
     */
    fun frame(socket: Int, message: String): Boolean =
      Library.frame(handle, socket.toLong(), message)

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

    /**
     * POSTs the `size` bytes the POST `op` sends to `uploadUrl`, read a chunk at a time as OkHttp
     * writes the body, and answers the response's status and body. Nothing but its answer ends it:
     * the core keeps that answer across its replication client's end.
     */
    fun upload(uploadUrl: String, contentType: String?, op: Int, size: Long): Pair<Int, String> {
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
            val chunk = Library.transferChunk(handle, op, index, buffer) ?: return
            sink.write(chunk)
            buffer = chunk
            index += 1
          }
        }
      }
      val request = Request.Builder().url(uploadUrl).post(body).build()
      return OkHttpClientProvider.getOkHttpClient().newCall(request).execute().use { response ->
        response.code to (response.body?.string() ?: "")
      }
    }

    /**
     * GETs `url` and appends its body to the stage the read `op` fills in the pieces it receives,
     * answering the response's status; a body that is not the file (a failure's) is left unread.
     */
    fun download(url: String, op: Int, chunk: Int): Int {
      val call = OkHttpClientProvider.getOkHttpClient().newCall(Request.Builder().url(url).build())
      downloads.add(call)
      try {
        return call.execute().use { response ->
          val source = response.body?.source()
          if (response.isSuccessful && source != null) {
            val piece = ByteBuffer.allocateDirect(chunk)
            while (true) {
              piece.clear()
              if (source.read(piece) == -1) break
              Library.transferAppend(handle, op, piece, piece.position())
            }
          }
          response.code
        }
      } finally {
        downloads.remove(call)
      }
    }

    /**
     * Cancels every download in flight: the core abandoned its one transfer, or the store closed.
     * An upload ends by its answer alone.
     */
    fun abortDownloads() {
      for (call in downloads) call.cancel()
    }

    fun close() {
      connectivity.unregisterNetworkCallback(reachability)
      abortDownloads()
      sockets.closeAll()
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

/** The replication client's sockets, by the id the JavaScript host gave each. */
private class Sockets {
  private val open = ConcurrentHashMap<Int, Socket>()

  fun open(id: Int, request: Request, opened: Long, frame: (String) -> Boolean) {
    val socket = Socket(frame, opened)
    socket.ended = { open.remove(id, socket) }
    open[id] = socket
    socket.start(request)
  }

  fun gone(id: Int, token: Long) {
    val socket = open[id] ?: return Native.settle(token, true, "websocket closed".utf8(), 0.0)
    socket.whenGone(token)
  }

  fun send(id: Int, message: String) {
    open[id]?.send(message)
  }

  fun close(id: Int, code: Int, reason: String) {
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
private class Socket(private val frame: (String) -> Boolean, private var opened: Long?) :
  WebSocketListener() {
  private var socket: WebSocket? = null
  private var reason: String? = null
  private var waiting: Long? = null
  var ended: (() -> Unit)? = null

  fun start(request: Request) {
    socket = OkHttpClientProvider.getOkHttpClient().newWebSocket(request, this)
  }

  override fun onOpen(webSocket: WebSocket, response: Response) {
    val token = synchronized(this) { opened.also { opened = null } }
    if (token != null) Native.settle(token, true, null, 0.0)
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

  fun whenGone(token: Long) {
    val ended = synchronized(this) { reason ?: run { waiting = token; null } }
    if (ended != null) Native.settle(token, true, ended.utf8(), 0.0)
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
    if (pending != null) Native.settle(pending, false, text.utf8(), 0.0)
    if (gone != null) Native.settle(gone, true, text.utf8(), 0.0)
    ended?.invoke()
    ended = null
  }

  private companion object {
    const val ACTOR_ENDED = "the replication actor ended"
  }
}
