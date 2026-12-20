package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.wire.CoreAnswer
import sh.estifanos.convex.embedded.wire.CoreInput
import sh.estifanos.convex.embedded.wire.HostFailure
import sh.estifanos.convex.embedded.wire.HostFailureKind
import sh.estifanos.convex.embedded.wire.Stand
import kotlinx.coroutines.launch

/// docs/spec/runtime/kotlin.yaml, Signed; docs/spec/runtime/calls.yaml, Providers
internal fun interface TokenSource {
  suspend fun token(refresh: Boolean): String?
}

/// docs/spec/runtime/kotlin.yaml, Signed; docs/spec/runtime/calls.yaml, Providers
internal class Identity(private val device: Device) {
  private var source: TokenSource? = null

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
    device.ask {
      this.source = source
      CoreInput.Auth(it, provider = current ?: 0, source = source != null, fresh = true)
    }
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
