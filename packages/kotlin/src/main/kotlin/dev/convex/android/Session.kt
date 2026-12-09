package dev.convex.android

import dev.convex.embedded.Device
import dev.convex.embedded.wire.PeersDevice
import dev.convex.embedded.wire.PeersRoom
import dev.convex.embedded.wire.PeersUser
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update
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
 * A room this device is seated in (docs/spec/sync/peers.yaml, Observed): its audience row's id, and
 * each member account but this device alone, by the user id its verified keyring log names, never
 * the deployment's word; [deepest], the device the room's unheld reference of greatest depth blames
 * (Checked), evidence and never proof, null while none is held; and [convicted], each device a fork
 * proof this device holds convicts (Forked).
 */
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

    /** A device the report names: its user and its key, as `keys.devices()` lists it. */
    data class Device(val user: String, val device: String) {
        internal constructor(device: PeersDevice) : this(device.user, device.device)
    }
}

/**
 * How far a member's edits have reached this device: the turns of its devices this device holds
 * and those it has heard of, and [via], the user whose device carries them to this one (the member
 * itself when linked directly), null while no link does.
 */
data class PeerMember(val user: String, val held: Long, val heard: Long, val via: String?) {
    internal constructor(user: PeersUser) : this(user.user, user.held, user.heard, user.via)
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
    /** The handle's state, the one value its close and the collector change, each atomically. */
    private val state = MutableStateFlow(opened(device.shared.value))

    /** The session's state: the current one, then each move. */
    val stateFlow: StateFlow<SessionState> = state.asStateFlow()

    private val following = device.scope.launch {
        device.shared.collect { shared -> state.update { if (it is SessionState.Closed) it else opened(shared) } }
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
        if (state.getAndUpdate { SessionState.Closed } is SessionState.Closed) return
        following.cancel()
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
