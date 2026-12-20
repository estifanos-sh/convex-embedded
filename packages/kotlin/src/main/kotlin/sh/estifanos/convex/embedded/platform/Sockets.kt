package sh.estifanos.convex.embedded.platform

import sh.estifanos.convex.embedded.host.Native
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.HostFailure
import sh.estifanos.convex.embedded.wire.HostFailureKind
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

/// docs/spec/runtime/kotlin.yaml, Lines
internal class Sockets(private val owner: Owner) {
  // docs/spec/runtime/kotlin.yaml, Lines
  private val client = OkHttpClient.Builder()
    .connectTimeout(0, TimeUnit.MILLISECONDS)
    .readTimeout(0, TimeUnit.MILLISECONDS)
    .writeTimeout(0, TimeUnit.MILLISECONDS)
    .build()
  private var state: State = State.Idle

  /// docs/spec/runtime/kotlin.yaml, Lines
  private sealed interface State {
    data object Idle : State

    data class Primed(val line: Line) : State

    data class Held(val line: Line) : State

    data object Down : State
  }

  /// docs/spec/runtime/kotlin.yaml, Lines
  private sealed interface Link {
    data object Primed : Link

    data object Accepted : Link

    data class Dialed(val socket: Long) : Link

    data class Open(val socket: Long) : Link

    data class Framed(val socket: Long) : Link

    data object Dropped : Link
  }

  private inner class Line(link: Link, val url: String, val header: String) : WebSocketListener() {
    val link = AtomicReference(link)
    /// docs/spec/runtime/kotlin.yaml, Lines
    val ready = CountDownLatch(1)

    /// docs/spec/runtime/kotlin.yaml, Lines
    val live: Boolean get() = (state as? State.Held)?.line === this

    val web: WebSocket = client.newWebSocket(request(url, header), this)

    override fun onOpen(webSocket: WebSocket, response: Response) {
      owner.scope.launch {
        if ((state as? State.Primed)?.line === this@Line) link.compareAndSet(Link.Primed, Link.Accepted) else if (live) open(this@Line)
      }
    }

    override fun onMessage(webSocket: WebSocket, text: String) {
      ready.await()
      val socket = when (val now = link.get()) {
        is Link.Open -> if (link.compareAndSet(now, Link.Framed(now.socket))) now.socket.also { Platform.mark("frame") } else return
        is Link.Framed -> now.socket
        Link.Primed, Link.Accepted, is Link.Dialed, Link.Dropped -> return
      }
      val unread = Native.frame(owner.handle, socket, text) ?: return
      owner.scope.launch {
        if (!live) return@launch
        drop(this@Line, 1000, unread)
        owner.give(CoreInput.Closed(socket, unread))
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
      owner.scope.launch {
        if ((state as? State.Primed)?.line === this@Line) state = State.Idle
        if (!live) return@launch
        state = State.Down
        when (was) {
          is Link.Open -> owner.give(CoreInput.Closed(was.socket, reason, code))
          is Link.Framed -> owner.give(CoreInput.Closed(was.socket, reason, code))
          is Link.Dialed ->
            owner.give(CoreInput.Connected(was.socket, failure = HostFailure(HostFailureKind.Network, reason)))
          Link.Primed, Link.Accepted, Link.Dropped -> Unit
        }
      }
    }
  }

  /** docs/spec/sync/driver.yaml, Early */
  fun prime(url: String, convexClientHeader: String) {
    if (state != State.Idle) return
    state = State.Primed(Line(Link.Primed, url, convexClientHeader))
  }

  fun connect(socket: Long, url: String, convexClientHeader: String) {
    Platform.mark("dial")
    val was = state
    state = State.Down
    when (was) {
      is State.Held -> drop(was.line, null, null)
      is State.Primed -> {
        val primed = was.line
        if (primed.url == url && primed.header == convexClientHeader) {
          if (primed.link.compareAndSet(Link.Primed, Link.Dialed(socket))) {
            state = State.Held(primed)
            return
          }
          if (primed.link.compareAndSet(Link.Accepted, Link.Dialed(socket))) {
            state = State.Held(primed)
            open(primed)
            return
          }
        }
        drop(primed, null, null)
      }
      State.Idle, State.Down -> Unit
    }
    state = State.Held(Line(Link.Dialed(socket), url, convexClientHeader))
  }

  private fun request(url: String, convexClientHeader: String): Request =
    Request.Builder().url(url).header("Convex-Client", convexClientHeader).build()

  /// docs/spec/runtime/kotlin.yaml, Lines
  private fun open(held: Line) {
    val was = held.link.get() as? Link.Dialed ?: return
    if (!held.link.compareAndSet(was, Link.Open(was.socket))) return
    Platform.mark("connected")
    owner.give(CoreInput.Connected(was.socket))
    held.ready.countDown()
  }

  /// docs/spec/runtime/kotlin.yaml, Lines
  fun send(socket: Long, message: String) {
    val held = (state as? State.Held)?.line ?: return
    val reason = "FailedToSendMessage: websocket is not connected"
    when (val now = held.link.get()) {
      is Link.Open, is Link.Framed -> {
        if (now.socket != socket) return
        if (held.web.send(message)) {
          if (now is Link.Open) Platform.mark("sent")
          return
        }
        drop(held, null, null)
        owner.give(CoreInput.Closed(socket, reason))
      }
      is Link.Dialed -> {
        if (now.socket != socket) return
        drop(held, null, null)
        owner.give(CoreInput.Connected(socket, failure = HostFailure(HostFailureKind.Network, reason)))
      }
      Link.Primed, Link.Accepted, Link.Dropped -> Unit
    }
  }

  fun close(socket: Long) {
    val held = (state as? State.Held)?.line ?: return
    if (held.link.get().socket == socket) drop(held, null, null)
  }

  fun closeAll() {
    when (val was = state) {
      is State.Primed -> drop(was.line, 1001, "the store closed")
      is State.Held -> drop(was.line, 1001, "the store closed")
      State.Idle, State.Down -> Unit
    }
    state = State.Down
  }

  /// docs/spec/runtime/kotlin.yaml, Lines
  private fun drop(held: Line, code: Int?, reason: String?) {
    val owned = when (val now = state) {
      is State.Primed -> now.line === held
      is State.Held -> now.line === held
      State.Idle, State.Down -> false
    }
    if (owned) state = State.Down
    val was = held.link.getAndSet(Link.Dropped)
    held.ready.countDown()
    when (was) {
      Link.Accepted, is Link.Open, is Link.Framed -> held.web.close(code ?: 1000, reason)
      Link.Primed, is Link.Dialed, Link.Dropped -> held.web.cancel()
    }
  }

  private val Link.socket: Long?
    get() = when (this) {
      is Link.Dialed -> socket
      is Link.Open -> socket
      is Link.Framed -> socket
      Link.Primed, Link.Accepted, Link.Dropped -> null
    }
}
