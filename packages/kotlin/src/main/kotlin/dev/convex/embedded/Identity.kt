package dev.convex.embedded

import dev.convex.embedded.wire.CoreAnswer
import dev.convex.embedded.wire.CoreInput
import dev.convex.embedded.wire.HostFailure
import dev.convex.embedded.wire.HostFailureKind
import dev.convex.embedded.wire.Stand
import kotlinx.coroutines.launch

/** A token source: the ID token the application's provider holds, fresh when `refresh` asks. */
internal fun interface TokenSource {
  suspend fun token(refresh: Boolean): String?
}

/**
 * The client's token provider, numbered by the core, which reads its token, admits the identity it
 * names, and runs every call as it. A provider cleared has no source, and its identity is the
 * unauthenticated one.
 */
internal class Identity(private val device: Device) {
  private var source: TokenSource? = null

  /** The provider the core numbered for this client, which its calls and watches are made as. */
  var current = 0L
    private set

  val stand: Stand get() = if (current == 0L) Stand.Any else Stand.Provider(current)

  suspend fun arrive() {
    current = when (val answer = device.ask { CoreInput.Arrive(it, hosted = device.deployment != null) }) {
      is CoreAnswer.Provider -> answer.provider
      else -> throw StoreFailure("the core numbered no provider")
    }
  }

  suspend fun install(source: TokenSource?) {
    device.ask {
      this.source = source
      CoreInput.Auth(it, provider = current, source = source != null, fresh = true)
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
