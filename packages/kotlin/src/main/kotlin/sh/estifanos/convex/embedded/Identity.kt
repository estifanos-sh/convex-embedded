package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.wire.CoreAnswer
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.HostFailure
import sh.estifanos.convex.embedded.wire.HostFailureKind
import sh.estifanos.convex.embedded.wire.Stand
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/// docs/spec/runtime/kotlin.yaml, Signed; docs/spec/runtime/calls.yaml, Providers
internal fun interface TokenSource {
  suspend fun token(refresh: Boolean): String?
}

/// docs/spec/runtime/kotlin.yaml, Signed; docs/spec/runtime/calls.yaml, Providers
internal class Identity(private val device: Device) {
  private var source: TokenSource? = null

  /// docs/spec/sync/auth/switch.yaml, Refused
  private var reporting: TokenSource? = null

  /// docs/spec/runtime/kotlin.yaml, Signed; docs/spec/runtime/calls.yaml, Providers
  var current: Long? = null
    private set

  val stand: Stand get() = current?.let { Stand.Provider(it) } ?: Stand.Any

  fun arrived(answer: CoreAnswer) {
    current = when (answer) {
      is CoreAnswer.Provider -> answer.provider
      else -> throw StoreFailure("the core numbered no provider")
    }
  }

  suspend fun install(source: TokenSource?) {
    val (call, answered) = withContext(device.host) {
      this@Identity.source = source
      reporting = null
      device.open(build = ::auth).also { (_, answered) ->
        answered.invokeOnCompletion { error ->
          if (error == null && this@Identity.source === source) reporting = source
        }
      }
    }
    try {
      answered.await()
    } finally {
      withContext(NonCancellable + device.host) { device.settled(call) }
    }
  }

  private fun auth(call: Long) = CoreInput.Auth(call, provider = current ?: 0, source = source != null, fresh = true)

  /// docs/spec/sync/auth/switch.yaml, Refused
  fun signedOut() {
    if (reporting == null || reporting !== source) return
    source = null
    reporting = null
    device.settled(device.open(build = ::auth).first)
  }

  fun token(op: Long, refresh: Boolean) {
    val source = source
    device.scope.launch {
      val input = try {
        CoreInput.Token(op, token = source?.token(refresh))
      } catch (error: Exception) {
        CoreInput.Token(op, failure = HostFailure(HostFailureKind.Provider, error.message ?: error.javaClass.simpleName))
      }
      device.give(input)
    }
  }
}
