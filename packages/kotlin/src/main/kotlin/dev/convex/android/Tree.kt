package dev.convex.android

import dev.convex.embedded.host.Native
import dev.convex.embedded.wire.WatchEdit
import java.util.IdentityHashMap
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.encoding.CompositeDecoder
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonPrimitive

internal fun tree(bytes: ByteArray): JsonElement = tree(Native.jsonWrite(bytes))

internal fun tree(json: String): JsonElement = compact(jsonApi.parseToJsonElement(json))

private fun compact(node: JsonElement): JsonElement = when (node) {
    is JsonObject -> JsonObject(fields(node, ::compact))
    is JsonArray -> JsonArray(Array(node.size) { compact(node[it]) }.asList())
    else -> node
}

private fun fields(node: JsonObject, each: (JsonElement) -> JsonElement = { it }): Fields {
    val held = node.entries.toTypedArray()
    return Fields(Array(held.size) { held[it].key }, Array(held.size) { each(held[it].value) })
}

private fun order(a: String, b: String): Int {
    for (i in 0 until minOf(a.length, b.length)) {
        val (x, y) = a[i] to b[i]
        if (x == y) continue
        if (x < '\uD800' || y < '\uD800') return x.compareTo(y)
        return unit(x) - unit(y)
    }
    return a.length - b.length
}

private fun unit(char: Char): Int = if (char >= '\uE000') char.code - 0x800 else char.code + 0x2000

private fun Array<String>.find(key: String): Int {
    var (low, high) = 0 to size - 1
    while (low <= high) {
        val middle = (low + high) ushr 1
        val above = order(this[middle], key)
        if (above < 0) low = middle + 1 else if (above > 0) high = middle - 1 else return middle
    }
    return -(low + 1)
}

/** An object's fields in Convex's order, ascending UTF-8, which `order` searches by. */
private class Fields(private val names: Array<String>, private val nodes: Array<JsonElement>) : AbstractMap<String, JsonElement>() {
    override val size: Int get() = names.size

    override val entries: Set<Map.Entry<String, JsonElement>>
        get() = object : AbstractSet<Map.Entry<String, JsonElement>>() {
            override val size: Int get() = names.size

            override fun iterator(): Iterator<Map.Entry<String, JsonElement>> =
                names.indices.asSequence().map { java.util.AbstractMap.SimpleImmutableEntry(names[it], nodes[it]) }.iterator()
        }

    override val keys: Set<String>
        get() = object : AbstractSet<String>() {
            override val size: Int get() = names.size

            override fun iterator(): Iterator<String> = names.iterator()

            override fun contains(element: String): Boolean = containsKey(element)
        }

    override val values: Collection<JsonElement> get() = nodes.asList()

    override fun containsKey(key: String): Boolean = names.find(key) >= 0

    override fun get(key: String): JsonElement? = names.find(key).let { if (it >= 0) nodes[it] else null }

    fun with(key: String, value: JsonElement?): Fields {
        val at = names.find(key)
        return when {
            at >= 0 && value != null -> Fields(names, nodes.copyOf().also { it[at] = value })
            at >= 0 -> Fields(
                names.filterIndexed { index, _ -> index != at }.toTypedArray(),
                nodes.filterIndexed { index, _ -> index != at }.toTypedArray(),
            )
            value != null -> {
                val into = -at - 1
                Fields(
                    Array(names.size + 1) { if (it < into) names[it] else if (it == into) key else names[it - 1] },
                    Array(names.size + 1) { if (it < into) nodes[it] else if (it == into) value else nodes[it - 1] },
                )
            }
            else -> this
        }
    }
}

/** Copies only the containers on each edit's path (docs/spec/queries/watches.yaml, Shared). */
internal fun JsonElement.landing(edits: List<WatchEdit>, encoded: ByteArray): JsonElement {
    val puts = tree(encoded) as? JsonArray ?: throw unlanded()
    var next = 0
    fun take(count: Int): List<JsonElement> {
        if (next + count > puts.size) throw unlanded()
        next += count
        return puts.subList(next - count, next)
    }
    return edits.fold(this) { root, edit ->
        when (edit) {
            is WatchEdit.Set -> {
                val put = take(1)[0]
                root.edited(edit.path, 0, false) { put }
            }
            is WatchEdit.Remove -> root.edited(edit.path, 0, false) { null }
            is WatchEdit.Splice -> {
                val put = take(edit.put.toInt())
                root.edited(edit.path, 0, true) { node ->
                    val held = node as? JsonArray ?: throw unlanded()
                    val (at, end) = edit.at.toInt() to (edit.at + edit.cut).toInt()
                    if (end > held.size) throw unlanded()
                    JsonArray(held.subList(0, at) + put + held.subList(end, held.size))
                }
            }
            is WatchEdit.Text -> root.edited(edit.path, 0, true) { node ->
                val held = (node as? JsonPrimitive)?.takeIf { it.isString }?.content ?: throw unlanded()
                val (at, end) = edit.at.toInt() to (edit.at + edit.cut).toInt()
                if (end > held.length) throw unlanded()
                JsonPrimitive(held.substring(0, at) + edit.put + held.substring(end))
            }
        }
    }
}

private fun JsonElement.edited(
    path: List<String>,
    depth: Int,
    whole: Boolean,
    change: (JsonElement?) -> JsonElement?,
): JsonElement {
    if (depth == path.size) return if (whole) change(this) ?: throw unlanded() else throw unlanded()
    val key = path[depth]
    val last = depth == path.size - 1 && !whole
    return when (this) {
        is JsonObject -> {
            val next = if (last) change(this[key]) else (this[key] ?: throw unlanded()).edited(path, depth + 1, whole, change)
            JsonObject(fields(this).with(key, next))
        }
        is JsonArray -> {
            val index = key.toIntOrNull()?.takeIf { it in indices } ?: throw unlanded()
            val items = toMutableList()
            items[index] = if (last) change(items[index]) ?: throw unlanded() else items[index].edited(path, depth + 1, whole, change)
            JsonArray(items)
        }
        else -> throw unlanded()
    }
}

internal fun unlanded(): ClientException = ClientException.EmbeddedException(
    "the core's watch edits do not land over the value the subscription holds", "EMBEDDED_INVARIANT", null)

internal class Memo {
    private class Made(val deserializer: DeserializationStrategy<*>, val value: Any?)

    private var last = IdentityHashMap<JsonElement, Made>(0)
    private var next = last

    fun <T> decode(deserializer: DeserializationStrategy<T>, tree: JsonElement): T {
        next = IdentityHashMap(last.size)
        try {
            return value(deserializer, tree)
        } finally {
            last = next
        }
    }

    @Suppress("UNCHECKED_CAST")
    fun <T> value(deserializer: DeserializationStrategy<T>, node: JsonElement): T {
        if (node !is JsonObject && node !is JsonArray) return jsonApi.decodeFromJsonElement(deserializer, node)
        next[node]?.let { if (it.deserializer === deserializer) return it.value as T }
        last[node]?.let {
            if (it.deserializer === deserializer) {
                next[node] = it
                return it.value as T
            }
        }
        val made = jsonApi.decodeFromJsonElement(Reading(deserializer, this), node)
        next[node] = Made(deserializer, made)
        return made
    }
}

/** Only a plugin-generated class or a collection reads through [Structure]: any other may cast its decoder to `JsonDecoder`. */
private class Reading<T>(private val inner: DeserializationStrategy<T>, private val memo: Memo) : DeserializationStrategy<T> {
    override val descriptor: SerialDescriptor get() = inner.descriptor

    override fun deserialize(decoder: Decoder): T =
        if (structured(inner)) inner.deserialize(Structure(decoder, memo)) else decoder.decodeSerializableValue(inner)

    companion object {
        @OptIn(kotlinx.serialization.InternalSerializationApi::class)
        fun structured(deserializer: DeserializationStrategy<*>): Boolean =
            deserializer is kotlinx.serialization.internal.GeneratedSerializer<*> ||
                deserializer is kotlinx.serialization.internal.AbstractCollectionSerializer<*, *, *>
    }
}

private class Structure(private val decoder: Decoder, private val memo: Memo) : Decoder by decoder {
    override fun beginStructure(descriptor: SerialDescriptor): CompositeDecoder =
        Elements(decoder.beginStructure(descriptor), memo)
}

private class Elements(private val composite: CompositeDecoder, private val memo: Memo) : CompositeDecoder by composite {
    override fun <T> decodeSerializableElement(
        descriptor: SerialDescriptor,
        index: Int,
        deserializer: DeserializationStrategy<T>,
        previousValue: T?,
    ): T = memo.value(deserializer, composite.decodeSerializableElement(descriptor, index, JsonElement.serializer()))

    override fun <T : Any> decodeNullableSerializableElement(
        descriptor: SerialDescriptor,
        index: Int,
        deserializer: DeserializationStrategy<T?>,
        previousValue: T?,
    ): T? {
        val node = composite.decodeSerializableElement(descriptor, index, JsonElement.serializer())
        return if (node is JsonNull && !deserializer.descriptor.isNullable) null else memo.value(deserializer, node)
    }
}
