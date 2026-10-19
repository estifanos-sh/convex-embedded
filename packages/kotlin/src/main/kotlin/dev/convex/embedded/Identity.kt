package dev.convex.embedded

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
 * The token providers the application installed, numbered for the core, which reads each one's
 * token, admits the identity it names, and runs every call as it. The newest provider is the one
 * calls stand as; a provider cleared has no source, and its identity is the unauthenticated one.
 */
internal class Identity(private val device: Device) {
  private val sources = HashMap<Long, TokenSource?>()
  private var issued = 0L

  /** The provider calls run as, or 0 before the application installed one. */
  var current = 0L
    private set

  val stand: Stand get() = if (current == 0L) Stand.Any else Stand.Provider(current)

  fun install(source: TokenSource?) {
    val provider = ++issued
    val replaces = current.takeIf { it != 0L }
    sources[provider] = source
    current = provider
    device.give(
      CoreInput.Auth(
        provider = provider,
        source = source != null,
        replaces = replaces,
        hosted = device.deployment != null,
      ),
    )
    if (replaces != null) sources.remove(replaces)
    device.scope.launch { device.replicate() }
  }

  fun token(op: Long, provider: Long, refresh: Boolean) {
    device.scope.launch {
      val input = try {
        if (!sources.containsKey(provider)) throw StoreFailure("the token provider was replaced")
        CoreInput.Token(op, token = sources[provider]?.token(refresh))
      } catch (error: Exception) {
        CoreInput.Token(op, failure = HostFailure(HostFailureKind.Provider, error.message ?: error.javaClass.simpleName))
      }
      device.give(input)
    }
  }
}
