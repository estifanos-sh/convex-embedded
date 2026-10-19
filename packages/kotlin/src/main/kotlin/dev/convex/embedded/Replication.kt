package dev.convex.embedded

import dev.convex.embedded.wire.Backoff
import dev.convex.embedded.wire.Contract
import dev.convex.embedded.wire.CoreAnswer
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.RemoteOptions
import dev.convex.embedded.wire.Scope
import dev.convex.embedded.wire.Tick
import android.util.Log
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.math.min
import kotlin.math.pow
import kotlin.random.Random

/**
 * The pull loop against the deployment. A local write, a tick the session delivered, a new
 * identity or a reconnect asks the core for one turn, which pushes what is queued and pulls what
 * the deployment holds. A turn that fails after the session attached waits for the next of those:
 * the session reconnects on its own clock and says so. Only an attach that failed, which leaves no
 * session to say anything, is asked again after the reconnect backoff.
 */
internal class Replication(private val device: Device, private val deployment: Deployment) {
  private enum class Phase { Idle, Pull, Stopped }

  private var phase = Phase.Idle
  private var woken = false
  private var progress = true
  private var attached: Long? = null
  private var uploads = Long.MAX_VALUE
  private var failures = 0
  private var retry: Job? = null

  /** Whether the session is connected to the deployment, as the last tick said. */
  var connected = false
    private set

  var onConnection: ((Boolean) -> Unit)? = null

  /** Attaches the session and starts the first turn. */
  fun start() {
    wake(progress = true)
  }

  /** A new token provider: the session attaches again as its identity. */
  fun restart() {
    wake(progress = true)
  }

  fun wake(progress: Boolean = false) {
    if (progress) this.progress = true
    when (phase) {
      Phase.Stopped -> Unit
      Phase.Pull -> woken = true
      Phase.Idle -> run()
    }
  }

  /** A tick the session delivered outside a pull. */
  fun tick(tick: Tick) {
    if (phase == Phase.Stopped) return
    settle(tick)
    if (tick.reconnected) wake()
  }

  fun ended(failure: String?) {
    attached = null
    if (terminal(failure)) {
      stop(failure)
      return
    }
    if (failure != null && phase != Phase.Stopped) wake()
  }

  /** The network went down: an attach waiting on the backoff clock waits for the network instead. */
  fun offline() {
    retry?.cancel()
    retry = null
    if (phase == Phase.Pull && attached == null) phase = Phase.Idle
  }

  /** The network came back: an attach that waited on it goes again. */
  fun online() {
    if (attached == null) wake()
  }

  private fun run() {
    phase = Phase.Pull
    woken = false
    val asked = progress
    progress = false
    device.scope.launch {
      var delayed: Long? = null
      try {
        attach()
        val answer = device.ask { CoreInput.Pull(it, asked) }
        if (answer is CoreAnswer.Tick) {
          settle(answer.tick)
          val pending = answer.tick.pending?.uploads ?: 0
          val drained = pending in 1 until uploads
          uploads = if (pending > 0) pending else Long.MAX_VALUE
          if (pending > 0) progress = true
          if (drained) woken = true
        }
        failures = 0
      } catch (error: Exception) {
        if (asked) progress = true
        if (terminal(error.message)) {
          stop(error.message)
          return@launch
        }
        if (device.state != Device.State.Open) {
          phase = Phase.Stopped
          return@launch
        }
        if (attached == null && device.sockets.online) delayed = wait()
      }
      if (phase == Phase.Stopped) return@launch
      phase = Phase.Idle
      when {
        delayed != null -> {
          phase = Phase.Pull
          retry = device.scope.launch {
            delay(delayed)
            retry = null
            phase = Phase.Idle
            run()
          }
        }
        woken -> run()
      }
    }
  }

  /** Convex's backoff for an attach that failed. */
  private fun wait(): Long {
    val wait = min(Backoff.longestMs.toDouble(), Backoff.firstMs * 2.0.pow(min(failures, 30)))
    failures += 1
    return (wait + wait * (Random.nextDouble() - 0.5)).toLong()
  }

  private suspend fun attach() {
    val provider = device.identity.current
    if (attached != null && attached != provider) {
      device.ask { CoreInput.Stop(it) }
      attached = null
    }
    if (attached != null) return
    device.ask {
      CoreInput.Start(
        it,
        RemoteOptions(
          url = deployment.url,
          schemaHash = device.schemaHash,
          moduleGraphHash = device.moduleGraphHash,
          contractId = Contract.WIRE,
          convexClientHeader = deployment.clientId,
          provider = provider.takeIf { held -> held != 0L },
        ),
      )
    }
    device.ask { CoreInput.Identity(it) }
    device.ask { CoreInput.Scope(it, Scope(emptyList(), emptyList())) }
    attached = provider
  }

  private fun settle(tick: Tick) {
    val state = tick.connected ?: return
    if (state == connected) return
    connected = state
    onConnection?.invoke(state)
  }

  fun stop(failure: String? = null) {
    phase = Phase.Stopped
    retry?.cancel()
    retry = null
    if (connected) {
      connected = false
      onConnection?.invoke(false)
    }
    if (failure == null) return
    Log.e("ConvexEmbedded", failure)
    if (REOPEN.any { failure.contains("[convex-embedded:$it]") }) device.fail(StoreFailure(failure))
  }

  /** Whether `message` names a failure no retry ends: a deployment this build cannot speak to, or a store its owner must reopen. */
  private fun terminal(message: String?): Boolean =
    message != null && (MISMATCH in message || REOPEN.any { "[convex-embedded:$it]" in message })

  private companion object {
    const val MISMATCH = "[convex-embedded:EMBEDDED_PROTOCOL_MISMATCH]"
    val REOPEN = listOf("EMBEDDED_COMMIT_INDETERMINATE", "EMBEDDED_STORE_ENDED")
  }
}
