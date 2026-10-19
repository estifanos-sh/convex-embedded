package dev.convex.embedded

import dev.convex.embedded.mobile.Native
import dev.convex.embedded.wire.Backoff
import dev.convex.embedded.wire.CoreInput
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import kotlin.math.min
import kotlin.math.pow
import kotlin.random.Random

/** The replication driver has ended, so nothing reads a socket's frames any more. */
private const val ACTOR_ENDED = "the replication actor ended"

/** Convex's own silence bound: a connection that hears nothing for this long is closed. */
private const val SILENCE_MS = 60_000L

/** Convex's first backoff after a close the client itself made (`WebSocketManager.nextBackoff`, reason "client"). */
private const val CLIENT_CLOSE_MS = 100L

/** Convex's first backoff after a close whose reason starts with the key (`serverDisconnectErrors`); any other is `Backoff.firstMs`. */
private val SERVER_CLOSE_MS = listOf(
  "InternalServerError" to 1_000L,
  "SubscriptionsWorkerFullError" to 3_000L,
  "TooManyConcurrentRequests" to 3_000L,
  "CommitterFullError" to 3_000L,
  "AwsTooManyRequestsException" to 3_000L,
  "ExecuteFullError" to 3_000L,
  "SystemTimeoutError" to 3_000L,
  "ExpiredInQueue" to 3_000L,
  "VectorIndexesUnavailable" to 1_000L,
  "SearchIndexesUnavailable" to 1_000L,
  "TableSummariesUnavailable" to 1_000L,
  "VectorIndexTooLarge" to 3_000L,
  "SearchIndexTooLarge" to 3_000L,
  "TooManyWritesInTimePeriod" to 3_000L,
)

/**
 * The replication client's sockets, which OkHttp owns. OkHttp reads a socket's next frame only once
 * `onMessage` returns, so `onMessage` waits until the core took the frame it was handed: the rest
 * stay in the TCP connection, and nothing queues here. Two of the three host clocks are this class's:
 * the reconnect backoff, armed only while the network is up and the deployment unreachable, and the
 * silence bound of the open connection. The backoff is the one clock of every wait the core asks
 * for: its first wait follows how the last connection ended.
 */
internal class Sockets(private val device: Device) {
  // OkHttp ends a connect, read or write after 10 s by default; a wait here ends on its event.
  private val client = OkHttpClient.Builder()
    .connectTimeout(0, TimeUnit.MILLISECONDS)
    .readTimeout(0, TimeUnit.MILLISECONDS)
    .writeTimeout(0, TimeUnit.MILLISECONDS)
    .build()
  private var line: Line? = null
  private var timer: Job? = null
  private var failures = 0
  private var first = Backoff.firstMs
  var online = true
    private set

  private inner class Line(val socket: Long) : WebSocketListener() {
    var web: WebSocket? = null
    var opened = false
    var silence: Job? = null

    /** Whether the host still holds this line: a superseded line's events reach nothing. */
    val live: Boolean get() = line === this

    override fun onOpen(webSocket: WebSocket, response: Response) {
      device.scope.launch {
        if (!live) return@launch
        opened = true
        listen(this@Line)
        device.give(CoreInput.Connected(socket))
      }
    }

    override fun onMessage(webSocket: WebSocket, text: String) {
      device.scope.launch { if (live) listen(this@Line) }
      val taken = Native.frame(device.handle, socket, text)
      if (!taken) {
        device.scope.launch {
          if (!live) return@launch
          drop(this@Line, 1000, ACTOR_ENDED)
          first = CLIENT_CLOSE_MS
          device.give(CoreInput.Closed(socket, ACTOR_ENDED))
        }
      }
    }

    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
      webSocket.close(code, null)
      gone(reason.ifEmpty { "websocket closed with code $code" })
    }

    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
      gone(reason.ifEmpty { "websocket closed with code $code" })
    }

    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
      gone("websocket error: ${t.message ?: t.javaClass.simpleName}")
    }

    private fun gone(reason: String) {
      device.scope.launch {
        if (!live) return@launch
        line = null
        silence?.cancel()
        device.transfers.abort()
        first = SERVER_CLOSE_MS.firstOrNull { (prefix) -> reason.startsWith(prefix) }?.second ?: Backoff.firstMs
        if (opened) {
          device.give(CoreInput.Closed(socket, reason))
        } else {
          device.give(CoreInput.Connected(socket, failure = reason))
        }
      }
    }
  }

  fun connect(socket: Long, url: String, convexClientHeader: String) {
    line?.let { drop(it, null, null) }
    val made = Line(socket)
    line = made
    val request = Request.Builder().url(url).header("Convex-Client", convexClientHeader).build()
    made.web = client.newWebSocket(request, made)
  }

  fun send(socket: Long, message: String) {
    val held = line
    if (held == null || held.socket != socket || !held.opened || held.web?.send(message) != true) {
      first = CLIENT_CLOSE_MS
      device.give(CoreInput.Closed(socket, "websocket is not connected"))
    }
  }

  fun close(socket: Long) {
    val held = line ?: return
    if (held.socket == socket) drop(held, null, null)
  }

  fun closeAll() {
    line?.let { drop(it, 1001, "the store closed") }
    timer?.cancel()
    timer = null
  }

  /** Lets go of `held`: none of its events reaches the host again. */
  private fun drop(held: Line, code: Int?, reason: String?) {
    if (line === held) line = null
    held.silence?.cancel()
    device.transfers.abort()
    held.web?.close(code ?: 1000, reason)
  }

  /** Arms the silence bound again, as Convex's client does on an open and on every frame. */
  private fun listen(held: Line) {
    held.silence?.cancel()
    held.silence = device.scope.launch {
      delay(SILENCE_MS)
      if (!held.live) return@launch
      drop(held, null, null)
      first = CLIENT_CLOSE_MS
      device.give(CoreInput.Closed(held.socket, "InactiveServer"))
    }
  }

  /** The reconnect clock: Convex's backoff, armed when the driver begins a wait on it. */
  fun backoff() {
    if (timer != null || !online) return
    val wait = min(Backoff.longestMs.toDouble(), first * 2.0.pow(min(failures, 30)))
    first = Backoff.firstMs
    failures += 1
    val jittered = wait + wait * (Random.nextDouble() - 0.5)
    timer = device.scope.launch {
      delay(jittered.toLong())
      timer = null
      device.give(CoreInput.Retry)
    }
  }

  /** Everything that failed has succeeded since the clock last fired: its failures start over. */
  fun synced() {
    failures = 0
  }

  /** The network went up or down: either way a wait armed ends, up by the driver's retry. */
  fun network(online: Boolean) {
    this.online = online
    timer?.cancel()
    timer = null
    device.give(CoreInput.Network(online))
    if (online) device.replication?.online()
  }
}
