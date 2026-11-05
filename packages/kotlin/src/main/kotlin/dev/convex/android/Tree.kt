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

internal fun tree(json: String): JsonElement = Compact().node(jsonApi.parseToJsonElement(json), 0)

/** Objects at one depth share their names array while their keys repeat, as a page's rows do. */
private class Compact {
    private val names = ArrayList<Array<String>>()

    fun node(node: JsonElement, depth: Int): JsonElement = when (node) {
        is JsonObject -> {
            val held = node.entries.toTypedArray()
            JsonObject(Fields(shared(held, depth), Array(held.size) { node(held[it].value, depth + 1) }))
        }
        is JsonArray -> JsonArray(Array(node.size) { node(node[it], depth + 1) }.asList())
        else -> node
    }

    private fun shared(held: Array<Map.Entry<String, JsonElement>>, depth: Int): Array<String> {
        while (names.size <= depth) names.add(emptyArray())
        val last = names[depth]
        if (last.size == held.size && held.indices.all { last[it] == held[it].key }) return last
        return Array(held.size) { held[it].key }.also { names[depth] = it }
    }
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
private class Fields(val names: Array<String>, val nodes: Array<JsonElement>) : AbstractMap<String, JsonElement>() {
    override val size: Int get() = names.size

    override val entries: Set<Map.Entry<String, JsonElement>>
        get() = object : AbstractSet<Map.Entry<String, JsonElement>>() {
            override val size: Int get() = names.size

            override fun iterator(): Iterator<Map.Entry<String, JsonElement>> =
                names.indices.asSequence().map { java.util.AbstractMap.SimpleImmutableEntry(names[it], nodes[it]) }.iterator()
        }

    override val keys: Set<String> get() = Keys(this)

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

/** What `JsonObject.keys` hands back, through which an object reaches its [Fields] without a copy. */
private class Keys(val fields: Fields) : AbstractSet<String>() {
    override val size: Int get() = fields.size

    override fun iterator(): Iterator<String> = fields.names.iterator()

    override fun contains(element: String): Boolean = fields.containsKey(element)
}

private val JsonObject.fields: Fields
    get() = (keys as? Keys)?.fields ?: Fields(keys.toTypedArray(), values.toTypedArray())

internal fun JsonElement.json(capacity: Int): String = StringBuilder(capacity).also { it.write(this) }.toString()

private fun StringBuilder.write(node: JsonElement) {
    when (node) {
        is JsonObject -> {
            val fields = node.fields
            append('{')
            for (at in fields.names.indices) {
                if (at > 0) append(',')
                quoted(fields.names[at])
                append(':')
                write(fields.nodes[at])
            }
            append('}')
        }
        is JsonArray -> {
            append('[')
            for (at in node.indices) {
                if (at > 0) append(',')
                write(node[at])
            }
            append(']')
        }
        is JsonPrimitive -> if (node.isString) quoted(node.content) else append(node.content)
    }
}

private fun StringBuilder.quoted(text: String) {
    append('"')
    var from = 0
    for (at in text.indices) {
        val char = text[at]
        val escape = when {
            char == '"' -> "\\\""
            char == '\\' -> "\\\\"
            char == '\n' -> "\\n"
            char == '\r' -> "\\r"
            char == '\t' -> "\\t"
            char == '\b' -> "\\b"
            char == '\u000C' -> "\\f"
            char < ' ' -> "\\u00" + HEX[char.code shr 4] + HEX[char.code and 0xf]
            else -> continue
        }
        append(text, from, at).append(escape)
        from = at + 1
    }
    append(text, from, text.length).append('"')
}

private const val HEX = "0123456789abcdef"

/** Copies only the containers on each edit's path (docs/spec/queries/watches.yaml, Shared), telling [memo] what they replace. */
internal fun JsonElement.landing(edits: List<WatchEdit>, encoded: ByteArray, memo: Memo): JsonElement {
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
                root.edited(edit.path, 0, false, memo) { memo.removed(it); put }
            }
            is WatchEdit.Remove -> root.edited(edit.path, 0, false, memo) { memo.removed(it); null }
            is WatchEdit.Splice -> {
                val put = take(edit.put.toInt())
                root.edited(edit.path, 0, true, memo) { node ->
                    val held = node as? JsonArray ?: throw unlanded()
                    val (at, end) = edit.at.toInt() to (edit.at + edit.cut).toInt()
                    if (end > held.size) throw unlanded()
                    for (cut in at until end) memo.removed(held[cut])
                    val items = Array(held.size - (end - at) + put.size) {
                        if (it < at) held[it] else if (it < at + put.size) put[it - at] else held[it - at - put.size + end]
                    }
                    JsonArray(items.asList()).also { memo.replaced(held, it) }
                }
            }
            is WatchEdit.Text -> root.edited(edit.path, 0, true, memo) { node ->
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
    memo: Memo,
    change: (JsonElement?) -> JsonElement?,
): JsonElement {
    if (depth == path.size) return if (whole) change(this) ?: throw unlanded() else throw unlanded()
    val key = path[depth]
    val last = depth == path.size - 1 && !whole
    val edited = when (this) {
        is JsonObject -> {
            val next = if (last) change(this[key]) else (this[key] ?: throw unlanded()).edited(path, depth + 1, whole, memo, change)
            JsonObject(fields.with(key, next))
        }
        is JsonArray -> {
            val index = key.toIntOrNull()?.takeIf { it in indices } ?: throw unlanded()
            val items = toTypedArray()
            items[index] = if (last) change(items[index]) ?: throw unlanded() else items[index].edited(path, depth + 1, whole, memo, change)
            JsonArray(items.asList())
        }
        else -> throw unlanded()
    }
    memo.replaced(this, edited)
    return edited
}

internal fun unlanded(): ClientException = ClientException.EmbeddedException(
    "the core's watch edits do not land over the value the subscription holds", "EMBEDDED_INVARIANT", null)

internal class Memo {
    private class Made(val deserializer: DeserializationStrategy<*>, val value: Any?, val element: DeserializationStrategy<*>?)

    private val made = IdentityHashMap<JsonElement, Made>()
    private val was = IdentityHashMap<JsonElement, JsonElement>()
    private val replaced = ArrayList<JsonElement>()
    private val removed = ArrayList<JsonElement>()

    fun replaced(old: JsonElement, new: JsonElement) {
        if (made.isEmpty()) return
        was[new] = old
        replaced.add(old)
    }

    fun removed(node: JsonElement?) {
        if (made.isNotEmpty() && (node is JsonObject || node is JsonArray)) removed.add(node)
    }

    fun <T> decode(deserializer: DeserializationStrategy<T>, tree: JsonElement): T {
        try {
            return value(deserializer, tree)
        } finally {
            for (node in replaced) made.remove(node)
            for (node in removed) forget(node)
            replaced.clear()
            removed.clear()
            was.clear()
        }
    }

    private fun forget(node: JsonElement) {
        when (node) {
            is JsonObject -> {
                made.remove(node)
                node.fields.nodes.forEach(::forget)
            }
            is JsonArray -> {
                made.remove(node)
                node.forEach(::forget)
            }
            else -> {}
        }
    }

    @Suppress("UNCHECKED_CAST")
    fun <T> value(deserializer: DeserializationStrategy<T>, node: JsonElement): T {
        if (node !is JsonObject && node !is JsonArray) return jsonApi.decodeFromJsonElement(deserializer, node)
        made[node]?.let { if (it.deserializer === deserializer) return it.value as T }
        val next = spliced(deserializer, node) ?: Reading(deserializer, this).let { Made(deserializer, jsonApi.decodeFromJsonElement(it, node), it.element) }
        made[node] = next
        return next.value as T
    }

    private fun spliced(deserializer: DeserializationStrategy<*>, node: JsonElement): Made? {
        if (node !is JsonArray) return null
        var prior = was[node]
        while (prior != null && !made.containsKey(prior)) prior = was[prior]
        val held = prior?.let { made[it] } ?: return null
        val before = held.value as? ArrayList<*> ?: return null
        val element = held.element
        if (held.deserializer !== deserializer || element == null || before.javaClass != ArrayList::class.java) return null
        if (prior !is JsonArray || before.size != prior.size) return null
        val shorter = minOf(prior.size, node.size)
        var head = 0
        while (head < shorter && prior[head] === node[head]) head++
        var tail = 0
        while (tail < shorter - head && prior[prior.size - 1 - tail] === node[node.size - 1 - tail]) tail++
        val middle = (head until node.size - tail).map { value(element, node[it]) }
        val items = ArrayList<Any?>(before)
        if (prior.size == node.size) {
            middle.forEachIndexed { at, item -> items[head + at] = item }
        } else {
            items.subList(head, prior.size - tail).clear()
            items.addAll(head, middle)
        }
        return Made(deserializer, items, element)
    }
}

/** Only a plugin-generated class or a collection reads through [Structure]: any other may cast its decoder to `JsonDecoder`. */
private class Reading<T>(private val inner: DeserializationStrategy<T>, private val memo: Memo) : DeserializationStrategy<T> {
    var element: DeserializationStrategy<*>? = null

    override val descriptor: SerialDescriptor get() = inner.descriptor

    override fun deserialize(decoder: Decoder): T =
        if (structured(inner)) inner.deserialize(Structure(decoder, this)) else decoder.decodeSerializableValue(inner)

    fun <T> value(deserializer: DeserializationStrategy<T>, node: JsonElement): T {
        element = deserializer
        return memo.value(deserializer, node)
    }

    companion object {
        @OptIn(kotlinx.serialization.InternalSerializationApi::class)
        fun structured(deserializer: DeserializationStrategy<*>): Boolean =
            deserializer is kotlinx.serialization.internal.GeneratedSerializer<*> ||
                deserializer is kotlinx.serialization.internal.AbstractCollectionSerializer<*, *, *>
    }
}

private class Structure(private val decoder: Decoder, private val reading: Reading<*>) : Decoder by decoder {
    override fun beginStructure(descriptor: SerialDescriptor): CompositeDecoder =
        Elements(decoder.beginStructure(descriptor), reading)
}

private class Elements(private val composite: CompositeDecoder, private val reading: Reading<*>) : CompositeDecoder by composite {
    override fun <T> decodeSerializableElement(
        descriptor: SerialDescriptor,
        index: Int,
        deserializer: DeserializationStrategy<T>,
        previousValue: T?,
    ): T = reading.value(deserializer, composite.decodeSerializableElement(descriptor, index, JsonElement.serializer()))

    override fun <T : Any> decodeNullableSerializableElement(
        descriptor: SerialDescriptor,
        index: Int,
        deserializer: DeserializationStrategy<T?>,
        previousValue: T?,
    ): T? {
        val node = composite.decodeSerializableElement(descriptor, index, JsonElement.serializer())
        return if (node is JsonNull && !deserializer.descriptor.isNullable) null else reading.value(deserializer, node)
    }
}
