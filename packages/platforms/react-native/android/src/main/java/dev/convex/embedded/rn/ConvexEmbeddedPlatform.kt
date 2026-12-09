package dev.convex.embedded.rn

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.webkit.MimeTypeMap
import com.facebook.react.bridge.ReactContext
import com.facebook.react.modules.blob.BlobModule
import com.facebook.react.modules.network.OkHttpClientProvider
import dev.convex.embedded.host.Native as Library
import java.io.File
import java.net.URI
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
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
import org.json.JSONObject

/**
 * What the platform performs for the C++ TurboModule (`cpp/ConvexEmbeddedPlatform.h`), which reaches
 * it through the library (`crates/host/src/abi/jni/android.rs`): sockets, transfers and an action's fetch
 * on React Native's own OkHttp client, files in the cache directory and React Native's blob module,
 * over the store the library opened under each handle. Each operation that answers ends once
 * through `Library.settle` (a fetch through `Library.fetched`) with its `token`, from whichever
 * thread finished.
 */
class ConvexEmbeddedPlatform(private val context: ReactContext) {
  private val stores = ConcurrentHashMap<Long, Store>()
  private val background = Executors.newCachedThreadPool()
  private val gate = Hold()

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

  fun opened(handle: Long) {
    val connectivity = context.getSystemService(ConnectivityManager::class.java)
    stores[handle] = Store(handle, Files.open(files), connectivity, Near(handle, context)).also { it.watch() }
  }

  /** The core's `advertise`: the local network's DNS-SD announces [key]'s endpoint at [port] and browses for the keys wanted. */
  fun advertise(handle: Long, key: ByteArray, port: Int) {
    stores[handle]?.near?.advertise(key, port)
  }

  /** The core's `browse`: the keys of [add] are wanted and those of [drop] no more, 32 bytes each. */
  fun browse(handle: Long, add: ByteArray, drop: ByteArray) {
    stores[handle]?.near?.browse(add, drop)
  }

  /** The core's `unlisten`: the advertisement and the browse end. */
  fun unadvertise(handle: Long) {
    stores[handle]?.near?.unadvertise()
  }

  fun closing(handle: Long) {
    stores.remove(handle)?.close()
  }

  fun socketOpen(
    handle: Long,
    id: Int,
    url: String,
    names: Array<String>,
    values: Array<String>,
    token: Long,
  ) {
    val store = stores[handle] ?: return fail(token, "Native store is closed.")
    val request = Request.Builder().url(url)
    for (index in names.indices) request.header(names[index], values[index])
    store.sockets.open(id, request.build(), token, {
      if (BuildConfig.DIAGNOSTICS) gate.pass()
      store.frame(id, it)
    })
  }

  fun socketGone(handle: Long, id: Int, token: Long) {
    val store = stores[handle] ?: return settle(token, "Native store is closed.")
    store.sockets.gone(id, token)
  }

  fun socketSend(handle: Long, id: Int, message: String) {
    stores[handle]?.sockets?.send(id, message)
  }

  fun socketClose(handle: Long, id: Int, code: Int, reason: String) {
    stores[handle]?.sockets?.close(id, code, reason)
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

  fun upload(
    handle: Long,
    url: String,
    contentType: String?,
    op: Int,
    size: Long,
    token: Long,
  ) = perform(token) {
    val (status, body) = open(handle).upload(url, contentType, op, size)
    Library.settle(token, true, body, status.toDouble())
  }

  fun download(handle: Long, url: String, op: Int, chunk: Int, token: Long) = perform(token) {
    Library.settle(token, true, null, open(handle).download(url, op, chunk).toDouble())
  }

  fun cancelDownload(handle: Long, op: Int) {
    stores[handle]?.cancelDownload(op)
  }

  /**
   * Settles what the secret slot [name] beside the store at [store] holds, a [synced] one, a
   * `recovery` slot, through Block Store as the Kotlin library keeps it, through
   * `Library.slotted`, on the Android library's own Keystore path (docs/spec/sync/keys.yaml, Slot);
   * the seed read is wiped once handed over, and a read refused is answered as its typed failure
   * record, which the store's open rejects with.
   */
  fun slotRead(store: String, name: String, synced: Boolean, token: Long) {
    background.execute {
      val secret = try {
        if (synced) Synced(context, Slot(store)).read(name) else Slot(store).read(name)
      } catch (error: Exception) {
        val code = (error as? Slot.Refused)?.code ?: Slot.STORAGE
        val record = JSONObject().put("code", code).put("message", error.message ?: error.javaClass.simpleName)
        return@execute Library.slotted(token, record.toString(), null)
      }
      try {
        Library.slotted(token, null, secret)
      } finally {
        secret?.fill(0)
      }
    }
  }

  /** docs/spec/sync/keys.yaml, Slot */
  fun slotDevice(store: String, name: String, count: Long, token: Long) {
    background.execute {
      val secret = try {
        Slot(store, context.noBackupFilesDir).device(name, count)
      } catch (error: Exception) {
        val code = (error as? Slot.Refused)?.code ?: Slot.STORAGE
        val record = JSONObject().put("code", code).put("message", error.message ?: error.javaClass.simpleName)
        return@execute Library.slotted(token, record.toString(), null)
      }
      try {
        Library.slotted(token, null, secret)
      } finally {
        secret?.fill(0)
      }
    }
  }

  fun slotFillDevice(store: String, name: String, secret: ByteArray, count: Long, token: Long) = perform(token) {
    try {
      Slot(store, context.noBackupFilesDir).fill(name, secret, count)
    } finally {
      secret.fill(0)
    }
    Library.settle(token, true, null, 0.0)
  }

  /** docs/spec/storage/durability.md, Marker */
  fun slotMark(store: String, name: String, count: Long, token: Long) = perform(token) {
    Slot(store, context.noBackupFilesDir).mark(name, count)
    Library.settle(token, true, null, 0.0)
  }

  /** Writes [secret] to the empty slot [name] beside the store at [store]; wiped once written. */
  fun slotFill(store: String, name: String, synced: Boolean, secret: ByteArray, token: Long) = perform(token) {
    try {
      if (synced) Synced(context, Slot(store)).fill(name, secret) else Slot(store).fill(name, secret)
    } finally {
      secret.fill(0)
    }
    Library.settle(token, true, null, 0.0)
  }

  /** Removes the slot [name] beside the store at [store]; an absent slot is empty already. */
  fun slotEmpty(store: String, name: String, synced: Boolean, token: Long) = perform(token) {
    if (synced) Synced(context, Slot(store)).empty(name) else Slot(store, context.noBackupFilesDir).empty(name)
    Library.settle(token, true, null, 0.0)
  }

  /** Removes every slot beside the store at [store], which a reset of that store clears. */
  fun slotClear(store: String, token: Long) = perform(token) {
    Slot(store).clear()
    Library.settle(token, true, null, 0.0)
  }

  /**
   * An action's fetch on React Native's client with redirects not followed: the action's `fetch`
   * follows them itself, as Convex's runtime does.
   */
  fun fetch(
    method: String,
    url: String,
    names: Array<String>,
    values: Array<String>,
    body: ByteArray?,
    token: Long,
  ) {
    background.execute {
      try {
        val request = Request.Builder().url(url)
        for (index in names.indices) request.addHeader(names[index], values[index])
        val verb = method
        // OkHttp refuses a POST with no body where fetch sends an empty one.
        val payload = body ?: if (verb == "GET" || verb == "HEAD") null else ByteArray(0)
        request.method(verb, payload?.toRequestBody())
        val client = OkHttpClientProvider.getOkHttpClient().newBuilder()
          .followRedirects(false)
          .followSslRedirects(false)
          .build()
        client.newCall(request.build()).execute().use { response ->
          val headers = response.headers
          Library.fetched(
            token,
            null,
            response.code,
            response.message,
            Array(headers.size) { headers.name(it) },
            Array(headers.size) { headers.value(it) },
            response.body?.bytes() ?: ByteArray(0),
            response.request.url.toString(),
          )
        }
      } catch (error: Throwable) {
        val message = error.message ?: error.javaClass.simpleName
        Library.fetched(token, message, 0, "", emptyArray(), emptyArray(), ByteArray(0), "")
      }
    }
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

  /** Diagnostics build: while held, no socket hands the replication client a frame. */
  fun hold(closed: Boolean) {
    check(BuildConfig.DIAGNOSTICS) { "hold() is part of the diagnostics build." }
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
    Library.settle(token, true, refusal, -1.0)

  private fun fail(token: Long, message: String) = Library.settle(token, false, message, 0.0)

  private fun settle(token: Long, text: String) = Library.settle(token, true, text, 0.0)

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

  private class Store(
    val handle: Long,
    val files: Files,
    private val connectivity: ConnectivityManager,
    val near: Near,
  ) {
    private val downloads = ConcurrentHashMap<Int, Call>()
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

    fun watch() = synchronized(reachability) {
      // Registering reports nothing while no network exists: the first report is read under the callback's lock.
      connectivity.registerDefaultNetworkCallback(reachability)
      if (connectivity.activeNetwork == null) Library.network(handle, false)
    }

    /**
     * Hands the replication driver one frame of `socket`, waiting until it took it on its credit:
     * null once taken, else the core's reason it reads no more. Only a socket's reader thread
     * calls it.
     */
    fun frame(socket: Int, message: String): String? =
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
      downloads[op] = call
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
        downloads.remove(op, call)
      }
    }

    /** Cancels the download the core abandoned; its answer still follows. An upload ends by its answer alone. */
    fun cancelDownload(op: Int) {
      downloads[op]?.cancel()
    }

    fun close() {
      near.close()
      connectivity.unregisterNetworkCallback(reachability)
      for (call in downloads.values) call.cancel()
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
    fun open(root: File): Files = Files(File(root, UUID.randomUUID().toString()))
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

  fun open(id: Int, request: Request, opened: Long, frame: (String) -> String?) {
    val socket = Socket(frame, opened) { open.remove(id, it) }
    open[id] = socket
    socket.start(request)
  }

  fun gone(id: Int, token: Long) {
    val socket = open[id] ?: return Library.settle(token, false, "websocket closed", 0.0)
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
private class Socket(
  private val frame: (String) -> String?,
  opened: Long,
  private val ended: (Socket) -> Unit,
) : WebSocketListener() {
  private sealed interface State {
    data class Asked(val token: Long, val gone: Long?) : State

    data class Open(val gone: Long?) : State

    data class Ended(val reason: String, val code: Int?) : State
  }

  private var state: State = State.Asked(opened, null)
  private var socket: WebSocket? = null

  /** A socket OkHttp refuses to start ends at once, so no caller is left holding its token. */
  fun start(request: Request) {
    try {
      val started = OkHttpClientProvider.getOkHttpClient().newWebSocket(request, this)
      synchronized(this) { socket = started }
    } catch (error: RuntimeException) {
      finish("websocket error: ${error.message ?: error.javaClass.simpleName}")
    }
  }

  override fun onOpen(webSocket: WebSocket, response: Response) {
    val token = synchronized(this) {
      when (val held = state) {
        is State.Asked -> {
          state = State.Open(held.gone)
          held.token
        }
        is State.Open, is State.Ended -> null
      }
    }
    if (token != null) Library.settle(token, true, null, 0.0)
  }

  override fun onMessage(webSocket: WebSocket, text: String) {
    val unread = try {
      frame(text)
    } catch (error: Exception) {
      webSocket.close(1011, null)
      finish("websocket error: ${error.message ?: error.javaClass.simpleName}")
      return
    }
    if (unread != null) close(1000, unread)
  }

  override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
    webSocket.close(code, null)
    finish(reason, code)
  }

  override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
    finish(reason, code)
  }

  override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
    finish("websocket error: ${t.message ?: t.javaClass.simpleName}")
  }

  fun send(message: String) {
    val socket = synchronized(this) { socket }
    if (socket?.send(message) != true) finish("websocket is not connected")
  }

  /** OkHttp holds a close until the socket opens, so one still connecting is cancelled. */
  fun close(code: Int, reason: String) {
    val (socket, asked) = synchronized(this) { socket to (state is State.Asked) }
    if (asked) socket?.cancel() else socket?.close(code, reason)
    finish(reason.ifEmpty { "websocket closed with code $code" })
  }

  fun whenGone(token: Long) {
    val ended = synchronized(this) {
      when (val held = state) {
        is State.Ended -> held
        is State.Asked -> {
          state = held.copy(gone = token)
          null
        }
        is State.Open -> {
          state = State.Open(token)
          null
        }
      }
    }
    if (ended != null) settle(token, ended.reason, ended.code)
  }

  private fun settle(token: Long, text: String, code: Int?) =
    Library.settle(token, code != null, text, (code ?: 0).toDouble())

  /** Ends the socket once: a connect still pending fails with `text`, a waiting host hears it. */
  private fun finish(text: String, code: Int? = null) {
    val held = synchronized(this) {
      state.also { if (it !is State.Ended) state = State.Ended(text, code) }
    }
    val (pending, gone) = when (held) {
      is State.Ended -> return
      is State.Asked -> held.token to held.gone
      is State.Open -> null to held.gone
    }
    if (pending != null) Library.settle(pending, false, text, 0.0)
    if (gone != null) settle(gone, text, code)
    ended(this)
  }
}

/**
 * The local network's DNS-SD for one store ([Nearby], the Android library's own), run on a thread
 * of its own that every call and callback of it is made on; what the browse finds reaches the core
 * as the `found` and `browsed` inputs.
 */
internal class Near(private val handle: Long, private val context: Context) : Reports {
  private val serial = Executors.newSingleThreadExecutor { Thread(it, "convex-embedded-nearby") }
  private var nearby: Nearby? = null

  override val executor: Executor = serial

  override fun post(work: () -> Unit) {
    try {
      serial.execute { work() }
    } catch (error: RejectedExecutionException) {
      Unit
    }
  }

  override fun found(key: ByteArray, addresses: ByteArray) = Library.found(handle, key, addresses)

  override fun browsed() = Library.browsed(handle)

  fun advertise(key: ByteArray, port: Int) = post {
    nearby?.close()
    nearby = Nearby(this, context, key, port)
  }

  fun browse(add: ByteArray, drop: ByteArray) = post { nearby?.browse(add, drop) }

  fun unadvertise() = post {
    nearby?.close()
    nearby = null
  }

  fun close() {
    unadvertise()
    serial.shutdown()
  }
}
