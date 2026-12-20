package dev.convex.android

import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.SerializationStrategy
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.serializer

/// docs/spec/mutations/optimistic.yaml, Plain; docs/spec/runtime/kotlin.yaml, Optimistic
class OptimisticLocalStore internal constructor(private val entries: Map<Optimism.Key, Optimism.Entry>) {
    internal val set = LinkedHashMap<Optimism.Key, Optimism.Laid>()

    /// docs/spec/mutations/optimistic.yaml, Plain
    inline fun <reified T> getQuery(name: String, args: Map<String, Any?>? = null): T? =
        getQuery(name, QueryArgs.of(args), jsonApi.serializersModule.serializer<T>())

    /// docs/spec/mutations/optimistic.yaml, Plain
    inline fun <reified T> getAllQueries(name: String): List<OptimisticQuery<T>> =
        getAllQueries(name, jsonApi.serializersModule.serializer<T>())

    /// docs/spec/mutations/optimistic.yaml, Plain
    inline fun <reified T> setQuery(name: String, args: Map<String, Any?>?, value: T) =
        setQuery(name, QueryArgs.of(args), value, jsonApi.serializersModule.serializer<T>())

    /// docs/spec/mutations/optimistic.yaml, Plain
    inline fun <reified T> setQuery(name: String, args: QueryArgs, value: T) =
        setQuery(name, args, value, jsonApi.serializersModule.serializer<T>())

    @PublishedApi
    internal fun <T> getQuery(name: String, args: QueryArgs, deserializer: DeserializationStrategy<T>): T? {
        val key = Optimism.Key(name, args.values)
        val tree = set[key]?.tree ?: entries[key]?.settled ?: return null
        return decoded(deserializer, tree)
    }

    @PublishedApi
    internal fun <T> getAllQueries(name: String, deserializer: DeserializationStrategy<T>): List<OptimisticQuery<T>> {
        val all = LinkedHashMap<Optimism.Key, OptimisticQuery<T>>()
        for ((key, entry) in entries) {
            if (key.name == name) all[key] = OptimisticQuery(QueryArgs(key.args), entry.settled?.let { decoded(deserializer, it) })
        }
        for ((key, laid) in set) {
            if (key.name == name) all[key] = OptimisticQuery(QueryArgs(key.args), decoded(deserializer, laid.tree))
        }
        return all.values.toList()
    }

    @PublishedApi
    internal fun <T> setQuery(name: String, args: QueryArgs, value: T, serializer: SerializationStrategy<T>) {
        set[Optimism.Key(name, args.values)] = Optimism.Laid(jsonApi.encodeToJsonElement(serializer, value))
    }

    private fun <T> decoded(deserializer: DeserializationStrategy<T>, tree: JsonElement): T? =
        try {
            jsonApi.decodeFromJsonElement(deserializer, tree)
        } catch (_: IllegalArgumentException) {
            null
        }
}

/// docs/spec/mutations/optimistic.yaml, Plain
data class OptimisticQuery<T>(val args: QueryArgs, val value: T?)

/// docs/spec/mutations/optimistic.yaml, Plain
class QueryArgs @PublishedApi internal constructor(@PublishedApi internal val values: Map<String, JsonElement>) {
    /// docs/spec/mutations/optimistic.yaml, Plain
    inline fun <reified T> get(key: String): T? {
        val tree = values[key] ?: return null
        return try {
            jsonApi.decodeFromJsonElement(jsonApi.serializersModule.serializer<T>(), tree)
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    override fun equals(other: Any?): Boolean = other is QueryArgs && other.values == values

    override fun hashCode(): Int = values.hashCode()

    @PublishedApi
    internal companion object {
        @PublishedApi
        internal fun of(args: Map<String, Any?>?): QueryArgs = QueryArgs(args?.mapValues { it.value.toJsonElement() } ?: emptyMap())
    }
}

/// docs/spec/mutations/optimistic.yaml, Plain
internal interface OptimisticSink {
    /// docs/spec/mutations/optimistic.yaml, Native
    val answered: Boolean

    fun show(tree: JsonElement): (() -> Unit)?

    fun restore(): (() -> Unit)?
}

/// docs/spec/runtime/kotlin.yaml, Main; docs/spec/mutations/optimistic.yaml, Plain
internal class Optimism {
    /// docs/spec/mutations/optimistic.yaml, Native
    data class Key(val name: String, val args: Map<String, JsonElement>)

    class Laid(val tree: JsonElement)

    class Entry {
        var settled: JsonElement? = null
        val sinks = LinkedHashSet<OptimisticSink>()
    }

    /// docs/spec/mutations/optimistic.yaml, Native
    class Update(val run: OptimisticLocalStore.() -> Unit) {
        sealed interface Phase {
            data object Laid : Phase

            data class Due(val after: Long) : Phase
        }

        var phase: Phase = Phase.Laid
    }

    private val entries = HashMap<Key, Entry>()
    private val updates = ArrayList<Update>()
    private var overlay: Map<Key, Laid> = emptyMap()
    /// docs/spec/mutations/optimistic.yaml, Native
    private val landed = LinkedHashSet<Key>()

    fun subscribe(key: Key, sink: OptimisticSink) {
        entries.getOrPut(key, ::Entry).sinks.add(sink)
        if (sink.answered) overlay[key]?.let { sink.show(it.tree)?.invoke() }
    }

    fun unsubscribe(key: Key, sink: OptimisticSink) {
        val entry = entries[key] ?: return
        entry.sinks.remove(sink)
        if (entry.sinks.isEmpty()) entries.remove(key)
    }

    /// docs/spec/mutations/optimistic.yaml, Native
    fun arrived(key: Key, tree: JsonElement?, show: () -> (() -> Unit)?): (() -> Unit)? {
        entries[key]?.settled = tree
        if (updates.isEmpty() && overlay.isEmpty()) return show()
        landed.add(key)
        return null
    }

    /// docs/spec/mutations/optimistic.yaml, Native
    fun apply(update: Update): Boolean {
        updates.add(update)
        return lay()
    }

    /// docs/spec/mutations/optimistic.yaml, Native
    fun drop(update: Update): Boolean {
        updates.remove(update)
        return lay()
    }

    /// docs/spec/mutations/optimistic.yaml, Native
    class Settled(val update: Update, val answered: Boolean)

    /// docs/spec/mutations/optimistic.yaml, Native
    fun land(settled: List<Settled>, releases: Long, holding: Boolean): Boolean {
        val before = updates.size
        for (each in settled) {
            if (each.answered && holding) each.update.phase = Update.Phase.Due(releases) else updates.remove(each.update)
        }
        updates.removeAll { (it.phase as? Update.Phase.Due)?.let { due -> releases > due.after } == true }
        if (updates.size == before && landed.isEmpty()) return false
        return lay()
    }

    private fun lay(): Boolean {
        val store = OptimisticLocalStore(entries)
        for (update in updates) update.run(store)
        val before = overlay
        overlay = LinkedHashMap(store.set)
        val moved = LinkedHashSet(landed)
        landed.clear()
        for ((key, laid) in overlay) if (before[key]?.tree != laid.tree) moved.add(key)
        for (key in before.keys) if (key !in overlay) moved.add(key)
        val resumes = ArrayList<() -> Unit>()
        var handed = false
        for (key in moved) {
            val entry = entries[key] ?: continue
            for (sink in entry.sinks) {
                if (!sink.answered) continue
                handed = true
                val laid = overlay[key]
                (if (laid != null) sink.show(laid.tree) else sink.restore())?.let(resumes::add)
            }
        }
        for (resume in resumes) resume()
        return handed
    }
}
