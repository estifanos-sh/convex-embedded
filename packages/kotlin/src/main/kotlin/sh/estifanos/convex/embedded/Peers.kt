package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.wire.PeersDevice
import sh.estifanos.convex.embedded.wire.PeersReport
import sh.estifanos.convex.embedded.wire.PeersRoom
import sh.estifanos.convex.embedded.wire.PeersUser

/// docs/spec/sync/peers.yaml, Gated, Observed
enum class PeerRefusal {
    CONTRACT,
    SCHEMA,
    IDENTITY,
    LIMIT;

    internal companion object {
        /// docs/spec/sync/peers.yaml, Gated, Observed
        fun decode(reason: String?): PeerRefusal? = entries.firstOrNull { it.name.lowercase() == reason }
    }
}

/// docs/spec/sync/peers.yaml, Observed
data class PeersState(val links: Int, val refused: PeerRefusal?, val rooms: List<PeerRoom>) {
    internal constructor(report: PeersReport) : this(
        report.links.toInt(),
        PeerRefusal.decode(report.refused),
        report.rooms.map(::PeerRoom),
    )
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
