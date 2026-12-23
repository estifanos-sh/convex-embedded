package sh.estifanos.convex.embedded

import sh.estifanos.convex.embedded.wire.PeersDevice
import sh.estifanos.convex.embedded.wire.PeersHead
import sh.estifanos.convex.embedded.wire.PeersPart
import sh.estifanos.convex.embedded.wire.PeersReport
import sh.estifanos.convex.embedded.wire.PeersRoom
import sh.estifanos.convex.embedded.wire.PeersScope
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
    internal constructor(head: PeersHead, rooms: List<PeerRoom>) : this(
        head.links.toInt(),
        PeerRefusal.decode(head.refused),
        rooms,
    )
}

/// docs/spec/sync/peers.yaml, Observed
internal class Reported {
    private data class Name(val table: String, val row: String) : Comparable<Name> {
        constructor(scope: PeersScope) : this(scope.table.orEmpty(), scope.row)

        override fun compareTo(other: Name): Int = compareValuesBy(this, other, Name::table, Name::row)
    }

    private class Held(val name: Name, val room: PeerRoom)

    private sealed interface State {
        data object Unheard : State

        class Heard(val head: PeersHead, val held: List<Held>) : State
    }

    private var state: State = State.Unheard

    /// docs/spec/sync/peers.yaml, Observed
    fun take(report: PeersReport): PeersState? {
        val stood = state
        val next =
            when (report) {
                is PeersReport.Whole -> State.Heard(report.head, merge(emptyList(), report.parts))
                is PeersReport.Moved ->
                    when (stood) {
                        State.Unheard -> return null
                        is State.Heard -> {
                            val moved = (report.left + report.parts.map { it.scope }).mapTo(HashSet(), ::Name)
                            State.Heard(
                                report.head ?: stood.head,
                                merge(stood.held.filter { it.name !in moved }, report.parts),
                            )
                        }
                    }
            }
        state = next
        return PeersState(next.head, next.held.map { it.room })
    }

    private fun merge(kept: List<Held>, parts: List<PeersPart>): List<Held> {
        val moved =
            parts
                .mapNotNull { part -> part.room?.let { Held(Name(part.scope), PeerRoom(it)) } }
                .sortedBy { it.name }
        val held = ArrayList<Held>(kept.size + moved.size)
        var at = 0
        for (next in moved) {
            while (at < kept.size && kept[at].name < next.name) held += kept[at++]
            held += next
        }
        held += kept.subList(at, kept.size)
        return held
    }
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
