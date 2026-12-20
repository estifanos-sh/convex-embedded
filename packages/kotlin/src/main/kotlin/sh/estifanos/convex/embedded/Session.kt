package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.Device
import sh.estifanos.convex.embedded.wire.PeersDevice
import sh.estifanos.convex.embedded.wire.PeersRoom
import sh.estifanos.convex.embedded.wire.PeersUser
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/// docs/spec/sync/peers.yaml, Gated, Stance
enum class PeerRefusal {
    CONTRACT,
    SCHEMA,
    IDENTITY,
    LIMIT;

    internal companion object {
        /// docs/spec/sync/peers.yaml, Gated, Stance
        fun decode(reason: String?): PeerRefusal? = entries.firstOrNull { it.name.lowercase() == reason }
    }
}

/// docs/spec/sync/peers.yaml, Stance
sealed class SessionState {
    data class Open(val links: Int, val refused: PeerRefusal?) : SessionState()

    data object Closed : SessionState()
}

/// docs/spec/sync/peers.yaml, Observed, Room, Checked, Forked
data class PeerRoom(
    val audience: String,
    val members: List<PeerMember>,
    val deepest: Device?,
    val convicted: List<Device>,
) {
    internal constructor(room: PeersRoom) : this(
        room.audience,
        room.members.map(::PeerMember),
        room.deepest?.let(::Device),
        room.convicted.map(::Device),
    )

    /// docs/spec/sync/peers.yaml, Observed
    data class Device(val user: String, val device: String) {
        internal constructor(device: PeersDevice) : this(device.user, device.device)
    }
}

/// docs/spec/sync/peers.yaml, Observed
data class PeerMember(val user: String, val held: Long, val heard: Long, val via: String?) {
    internal constructor(user: PeersUser) : this(user.user, user.held, user.heard, user.via)
}

/// docs/spec/runtime/kotlin.yaml, Session; docs/spec/sync/peers.yaml, Handle, Scope
class Session private constructor(private val client: MobileConvexClient, device: Device) {
    /// docs/spec/runtime/kotlin.yaml, Session
    private val state = MutableStateFlow(opened(device.shared.value))

    /// docs/spec/sync/peers.yaml, Stance
    val stateFlow: StateFlow<SessionState> = state.asStateFlow()

    private val following = device.scope.launch {
        device.shared.collect { shared -> state.update { if (it is SessionState.Closed) it else opened(shared) } }
    }

    /// docs/spec/runtime/kotlin.yaml, Session
    private fun opened(shared: SessionState): SessionState = shared as? SessionState.Open ?: SessionState.Open(0, null)

    /// docs/spec/sync/peers.yaml, Handle, Scope
    suspend fun close() {
        if (state.getAndUpdate { SessionState.Closed } is SessionState.Closed) return
        following.cancel()
        try {
            client.share(false)
        } catch (_: ClientException) {
        }
    }

    companion object {
        /// docs/spec/runtime/kotlin.yaml, Session; docs/spec/sync/peers.yaml, Handle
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
