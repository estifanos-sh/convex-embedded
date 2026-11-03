package dev.convex.embedded

import dev.convex.embedded.host.Native
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.HostFailure
import dev.convex.embedded.wire.HostFailureKind
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

/**
 * The replication client's sockets, which OkHttp owns. OkHttp reads a socket's next frame only once
 * `onMessage` returns, so `onMessage` waits until the core took the frame it was handed: the rest
 * stay in the TCP connection, and nothing queues here. The core keeps every clock of a socket, its
 * reconnect backoff and its silence close, and closes the socket through `close` when one fires.
 */
internal class Sockets(private val device: Device) {
  // OkHttp ends a connect, read or write after 10 s by default; a wait here ends on its event.
  private val client = OkHttpClient.Builder()
    .connectTimeout(0, TimeUnit.MILLISECONDS)
    .readTimeout(0, TimeUnit.MILLISECONDS)
    .writeTimeout(0, TimeUnit.MILLISECONDS)
    .build()
  private var line: Line? = null
  private var early: Line? = null
  private var dialed = false

  private inner class Line(socket: Long, val url: String, val header: String, primed: Boolean) :
    WebSocketListener() {
    @Volatile var socket = socket
    @Volatile var dropped = false
    /** Open once a dial holds this line or the host let go of it; `onMessage` waits for it. */
    val adopted = CountDownLatch(if (primed) 1 else 0)
    var web: WebSocket? = null
    var opened = false
    var framed = false

    /** Whether the host still holds this line: a superseded line's events reach nothing. */
    val live: Boolean get() = line === this

    override fun onOpen(webSocket: WebSocket, response: Response) {
      device.scope.launch {
        if (early === this@Line) opened = true else if (live) open(this@Line)
      }
    }

    override fun onMessage(webSocket: WebSocket, text: String) {
      adopted.await()
      if (dropped) return
      if (!framed) {
        framed = true
        Device.mark("frame")
      }
      val unread = Native.frame(device.handle, socket, text) ?: return
      device.scope.launch {
        if (!live) return@launch
        drop(this@Line, 1000, unread)
        device.give(CoreInput.Closed(socket, unread))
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
        if (early === this@Line) early = null
        if (!live) return@launch
        line = null
        if (opened) {
          device.give(CoreInput.Closed(socket, reason))
        } else {
          device.give(CoreInput.Connected(socket, failure = HostFailure(HostFailureKind.Network, reason)))
        }
      }
    }
  }

  /** docs/spec/sync/driver.yaml, Early */
  fun prime(url: String, convexClientHeader: String) {
    if (dialed || early != null) return
    val made = Line(0, url, convexClientHeader, primed = true)
    early = made
    made.web = client.newWebSocket(request(url, convexClientHeader), made)
  }

  fun connect(socket: Long, url: String, convexClientHeader: String) {
    line?.let { drop(it, null, null) }
    dialed = true
    early?.let { primed ->
      early = null
      if (primed.url == url && primed.header == convexClientHeader) {
        primed.socket = socket
        line = primed
        primed.adopted.countDown()
        if (primed.opened) open(primed)
        return
      }
      drop(primed, null, null)
    }
    val made = Line(socket, url, convexClientHeader, primed = false)
    line = made
    made.web = client.newWebSocket(request(url, convexClientHeader), made)
  }

  private fun request(url: String, convexClientHeader: String): Request =
    Request.Builder().url(url).header("Convex-Client", convexClientHeader).build()

  private fun open(held: Line) {
    Device.mark("connected")
    held.opened = true
    device.give(CoreInput.Connected(held.socket))
  }

  /**
   * Sends `message` on `socket`. A socket that cannot take it is let go of and its end reported
   * here, once; a socket the host no longer holds had its end reported when it was let go of.
   */
  fun send(socket: Long, message: String) {
    val held = line
    if (held == null || held.socket != socket) return
    if (held.opened && held.web?.send(message) == true) return
    drop(held, null, null)
    val reason = "FailedToSendMessage: websocket is not connected"
    if (held.opened) {
      device.give(CoreInput.Closed(socket, reason))
    } else {
      device.give(CoreInput.Connected(socket, failure = HostFailure(HostFailureKind.Network, reason)))
    }
  }

  fun close(socket: Long) {
    val held = line ?: return
    if (held.socket == socket) drop(held, null, null)
  }

  fun closeAll() {
    early?.let { drop(it, 1001, "the store closed") }
    line?.let { drop(it, 1001, "the store closed") }
  }

  /**
   * Lets go of `held`: none of its events reaches the host again. OkHttp holds a close until the
   * socket opens, so one still connecting is cancelled: a handshake that never answers would
   * otherwise keep its connection for good.
   */
  private fun drop(held: Line, code: Int?, reason: String?) {
    if (line === held) line = null
    if (early === held) early = null
    held.dropped = true
    held.adopted.countDown()
    if (held.opened) held.web?.close(code ?: 1000, reason) else held.web?.cancel()
  }
}
