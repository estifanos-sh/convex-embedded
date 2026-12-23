package sh.estifanos.convex.embedded

import kotlinx.serialization.json.JsonElement

/** docs/spec/runtime/kotlin.yaml, Subscribed, Closed */
internal interface Member : OptimisticSink {
    /** docs/spec/runtime/kotlin.yaml, Closed */
    fun stopped()
}

/** docs/spec/runtime/kotlin.yaml, Subscribed, Closed; docs/spec/mutations/optimistic.yaml, Native */
internal class Lifetime {
    private class Held(val key: Optimism.Key?, val member: Member)

    private sealed interface State {
        class Open(
            val held: HashMap<Long, Held> = HashMap(),
            val entries: HashMap<Optimism.Key, Optimism.Entry> = HashMap(),
        ) : State

        class Closed(val refused: HashSet<Long> = HashSet()) : State
    }

    private var state: State = State.Open()
    private var numbered = 0L

    /** docs/spec/runtime/kotlin.yaml, Subscribed */
    fun <M : Member> admit(key: Optimism.Key?, make: (Long) -> M): M =
        synchronized(this) {
            val id = ++numbered
            val member = make(id)
            when (val now = state) {
                is State.Open -> {
                    now.held[id] = Held(key, member)
                    if (key != null) now.entries.getOrPut(key) { Optimism.Entry() }.sinks[id] = member
                }
                is State.Closed -> now.refused.add(id)
            }
            member
        }

    fun holds(id: Long): Boolean =
        synchronized(this) {
            when (val now = state) {
                is State.Open -> id in now.held
                is State.Closed -> id in now.refused
            }
        }

    fun drop(id: Long) {
        synchronized(this) {
            when (val now = state) {
                is State.Open -> {
                    val key = now.held.remove(id)?.key ?: return
                    val entry = now.entries[key] ?: return
                    entry.sinks.remove(id)
                    if (entry.sinks.isEmpty()) now.entries.remove(key)
                }
                is State.Closed -> now.refused.remove(id)
            }
        }
    }

    /** docs/spec/runtime/kotlin.yaml, Closed */
    fun close(): List<Member> =
        synchronized(this) {
            val now = state as? State.Open ?: return emptyList()
            state = State.Closed()
            now.held.values.map { it.member }
        }

    /** docs/spec/mutations/optimistic.yaml, Native */
    fun arrived(key: Optimism.Key, tree: JsonElement?) {
        synchronized(this) { (state as? State.Open)?.entries?.get(key)?.settled = tree }
    }

    /** docs/spec/mutations/optimistic.yaml, Plain */
    fun settled(key: Optimism.Key): JsonElement? = synchronized(this) { (state as? State.Open)?.entries?.get(key)?.settled }

    /** docs/spec/mutations/optimistic.yaml, Plain */
    fun named(name: String): List<Pair<Optimism.Key, JsonElement?>> =
        synchronized(this) {
            (state as? State.Open)?.entries?.mapNotNull { (key, entry) -> (key to entry.settled).takeIf { key.name == name } }
                ?: emptyList()
        }

    /** docs/spec/mutations/optimistic.yaml, Native */
    fun sinks(key: Optimism.Key): List<Member> =
        synchronized(this) { (state as? State.Open)?.entries?.get(key)?.sinks?.values?.toList() ?: emptyList() }
}
