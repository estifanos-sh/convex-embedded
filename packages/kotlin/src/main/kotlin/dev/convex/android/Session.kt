package dev.convex.android

import dev.convex.embedded.Device
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** Why the latest link of a session was refused: an `EMBEDDED_PEER_REFUSED` reason (docs/spec/sync/peers.yaml, Gated). */
enum class PeerRefusal {
    CONTRACT,
    SCHEMA,
    IDENTITY,
    LIMIT;

    internal companion object {
        /** The refusal the core names `reason`, null for none. */
        fun decode(reason: String?): PeerRefusal? = entries.firstOrNull { it.name.lowercase() == reason }
    }
}

/**
 * Where a [Session] stands: open, with the member links whose handshake completed and the reason
 * the latest link was refused until a link opens, null for none; or closed.
 */
sealed class SessionState {
    data class Open(val links: Int, val refused: PeerRefusal?) : SessionState()

    data object Closed : SessionState()
}

/**
 * A session this device shares with its principal's other signed-in devices, the members the
 * deployment's directory names (docs/spec/sync/peers.yaml, Members): while any session of the store
 * is open, each write of this device reaches the members it links to as it lands, and theirs reach
 * it, before the deployment answers; every link is found and dialed by the device itself, and
 * nothing a member does changes what the deployment decides.
 *
 * Not in Convex's client; the TypeScript client's `Session` from `@estifanos-sh/convex-embedded/peer`.
 * Members on the local network are found through `NsdManager`, browsing from API 34; below it the
 * device advertises and is dialed by its peers, and dials them through a relay.
 */
class Session private constructor(private val client: MobileConvexClient, device: Device) {
    private val state = MutableStateFlow(opened(device.shared.value))
    @Volatile
    private var closed = false

    /** The session's state: the current one, then each move. */
    val stateFlow: StateFlow<SessionState> = state.asStateFlow()

    private val following = device.scope.launch {
        device.shared.collect { if (!closed) state.value = opened(it) }
    }

    /**
     * The state of this open handle as the store's `shared` names it: open while it is, whatever
     * the core last told, since only the last handle's close closes the store's session.
     */
    private fun opened(shared: SessionState): SessionState = shared as? SessionState.Open ?: SessionState.Open(0, null)

    /**
     * Closes this handle of the session, returned once its core let it go; the last one's close
     * drops every write of another member the deployment has not answered
     * (docs/spec/sync/peers.yaml, Closed). A second close returns at once.
     */
    suspend fun close() {
        synchronized(this) {
            if (closed) return
            closed = true
        }
        following.cancel()
        state.value = SessionState.Closed
        try {
            client.share(false)
        } catch (_: ClientException) {
        }
    }

    companion object {
        /**
         * Opens a session of [client]'s store, returned once its core holds the handle; it never
         * waits on a peer, the network or sign-in. From then on, once the deployment's directory
         * lists this device under the signed-in principal, each write it makes is shared.
         *
         * @throws ServerError with [ServerError.code] `EMBEDDED_CLOSED` for a client already
         *   closed, `EMBEDDED_UNSUPPORTED` for one whose calls reach no store of this device
         */
        suspend fun open(client: ConvexClient): Session {
            val embedded = client.ffiClient as? MobileConvexClient
                ?: throw ServerError(
                    "a session needs a client over this device's store",
                    code = EmbeddedErrorCode.UNSUPPORTED,
                )
            return try {
                Session(embedded, embedded.share(true))
            } catch (e: ClientException) {
                throw e.toError()
            }
        }
    }
}
