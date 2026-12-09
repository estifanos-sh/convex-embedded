package dev.convex.embedded

import dev.convex.embedded.host.Native
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.HostFailure
import dev.convex.embedded.wire.HostFailureKind
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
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
  private var state: State = State.Idle

  /**
   * The line the host holds, changed on the host's thread alone: none yet, one primed before the
   * core dialed (docs/spec/sync/driver.yaml, Early), the one the core dialed, or none since the
   * core dialed, until it dials again.
   */
  private sealed interface State {
    data object Idle : State

    data class Primed(val line: Line) : State

    data class Held(val line: Line) : State

    data object Down : State
  }

  /**
   * Where a socket stands: dialed, opened before the core asked for it (primed), told to the core
   * as connected, or let go of. Written on the host's thread, except that a line's own end moves
   * it to [Dropped] from OkHttp's thread, so the frame reader sees it.
   */
  private enum class Link { Dialed, Accepted, Open, Dropped }

  private inner class Line(socket: Long, val url: String, val header: String) : WebSocketListener() {
    /** The core's number for the socket, 0 while primed; set on the host's thread before [ready] opens. */
    @Volatile var socket = socket
    val link = AtomicReference(Link.Dialed)
    /** Open once the core holds this line as connected, or it went; `onMessage` waits for it. */
    val ready = CountDownLatch(1)
    var web: WebSocket? = null
    /** Whether a frame was read yet, on OkHttp's reader thread alone. */
    var framed = false

    /** Whether the host holds this line as the one the core dialed: a superseded line's events reach nothing. */
    val live: Boolean get() = (state as? State.Held)?.line === this

    override fun onOpen(webSocket: WebSocket, response: Response) {
      device.scope.launch {
        if ((state as? State.Primed)?.line === this@Line) link.compareAndSet(Link.Dialed, Link.Accepted) else if (live) open(this@Line)
      }
    }

    override fun onMessage(webSocket: WebSocket, text: String) {
      ready.await()
      if (link.get() != Link.Open) return
      if (!framed) {
        framed = true
        Device.mark("frame")
      }
      val socket = socket
      val unread = Native.frame(device.handle, socket, text) ?: return
      device.scope.launch {
        if (!live) return@launch
        drop(this@Line, 1000, unread)
        device.give(CoreInput.Closed(socket, unread))
      }
    }

    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
      webSocket.close(code, null)
      gone(reason, code.toLong())
    }

    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
      gone(reason, code.toLong())
    }

    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
      gone("websocket error: ${t.message ?: t.javaClass.simpleName}")
    }

    private fun gone(reason: String, code: Long? = null) {
      val was = link.getAndSet(Link.Dropped)
      ready.countDown()
      device.scope.launch {
        if ((state as? State.Primed)?.line === this@Line) state = State.Idle
        if (!live) return@launch
        state = State.Down
        if (was == Link.Open) {
          device.give(CoreInput.Closed(socket, reason, code))
        } else {
          device.give(CoreInput.Connected(socket, failure = HostFailure(HostFailureKind.Network, reason)))
        }
      }
    }
  }

  /** docs/spec/sync/driver.yaml, Early */
  fun prime(url: String, convexClientHeader: String) {
    if (state != State.Idle) return
    val made = Line(0, url, convexClientHeader)
    state = State.Primed(made)
    made.web = client.newWebSocket(request(url, convexClientHeader), made)
  }

  fun connect(socket: Long, url: String, convexClientHeader: String) {
    val was = state
    state = State.Down
    when (was) {
      is State.Held -> drop(was.line, null, null)
      is State.Primed -> {
        val primed = was.line
        if (primed.url == url && primed.header == convexClientHeader) {
          primed.socket = socket
          state = State.Held(primed)
          if (primed.link.get() == Link.Accepted) open(primed)
          return
        }
        drop(primed, null, null)
      }
      State.Idle, State.Down -> Unit
    }
    val made = Line(socket, url, convexClientHeader)
    state = State.Held(made)
    made.web = client.newWebSocket(request(url, convexClientHeader), made)
  }

  private fun request(url: String, convexClientHeader: String): Request =
    Request.Builder().url(url).header("Convex-Client", convexClientHeader).build()

  /** Tells the core [held] is connected, unless its own end came first, and lets its frames through. */
  private fun open(held: Line) {
    val was = held.link.get()
    if (was == Link.Dropped || !held.link.compareAndSet(was, Link.Open)) return
    Device.mark("connected")
    device.give(CoreInput.Connected(held.socket))
    held.ready.countDown()
  }

  /**
   * Sends `message` on `socket`. A socket that cannot take it is let go of and its end reported
   * here, once; a socket the host no longer holds had its end reported when it was let go of.
   */
  fun send(socket: Long, message: String) {
    val held = (state as? State.Held)?.line
    if (held == null || held.socket != socket) return
    val open = held.link.get() == Link.Open
    if (open && held.web?.send(message) == true) return
    drop(held, null, null)
    val reason = "FailedToSendMessage: websocket is not connected"
    if (open) {
      device.give(CoreInput.Closed(socket, reason))
    } else {
      device.give(CoreInput.Connected(socket, failure = HostFailure(HostFailureKind.Network, reason)))
    }
  }

  fun close(socket: Long) {
    val held = (state as? State.Held)?.line ?: return
    if (held.socket == socket) drop(held, null, null)
  }

  fun closeAll() {
    when (val was = state) {
      is State.Primed -> drop(was.line, 1001, "the store closed")
      is State.Held -> drop(was.line, 1001, "the store closed")
      State.Idle, State.Down -> Unit
    }
    state = State.Down
  }

  /**
   * Lets go of `held`: none of its events reaches the host again. OkHttp holds a close until the
   * socket opens, so one still connecting is cancelled: a handshake that never answers would
   * otherwise keep its connection for good.
   */
  private fun drop(held: Line, code: Int?, reason: String?) {
    val owned = when (val now = state) {
      is State.Primed -> now.line === held
      is State.Held -> now.line === held
      State.Idle, State.Down -> false
    }
    if (owned) state = State.Down
    val was = held.link.getAndSet(Link.Dropped)
    held.ready.countDown()
    if (was == Link.Accepted || was == Link.Open) held.web?.close(code ?: 1000, reason) else held.web?.cancel()
  }
}
