package dev.convex.android

import dev.convex.embedded.host.Native
import dev.convex.embedded.wire.WatchEdit
import java.util.IdentityHashMap
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.descriptors.StructureKind
import kotlinx.serialization.encoding.CompositeDecoder
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.JsonTransformingSerializer
import kotlinx.serialization.json.jsonPrimitive

internal fun tree(bytes: ByteArray): JsonElement = jsonApi.parseToJsonElement(Native.jsonWrite(bytes))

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
            val fields = LinkedHashMap(this)
            val next = if (last) change(fields[key]) else (fields[key] ?: throw unlanded()).edited(path, depth + 1, whole, change)
            if (next == null) fields.remove(key) else fields[key] = next
            JsonObject(fields)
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

/**
 * What a subscription's typed decodes made of each container of its tree, kept for the
 * containers the last decode read, so a container no edit reached is not decoded again.
 */
internal class Memo {
    private var last = IdentityHashMap<JsonElement, IdentityHashMap<DeserializationStrategy<*>, Any?>>()
    private var next = IdentityHashMap<JsonElement, IdentityHashMap<DeserializationStrategy<*>, Any?>>()

    fun <T> decode(deserializer: DeserializationStrategy<T>, tree: JsonElement): T =
        try {
            value(deserializer, tree)
        } finally {
            last = next
            next = IdentityHashMap()
        }

    @Suppress("UNCHECKED_CAST")
    fun <T> value(deserializer: DeserializationStrategy<T>, node: JsonElement): T {
        if (node !is JsonObject && node !is JsonArray) return jsonApi.decodeFromJsonElement(deserializer, node)
        next[node]?.let { if (it.containsKey(deserializer)) return it[deserializer] as T }
        last[node]?.let {
            if (it.containsKey(deserializer)) {
                val held = it[deserializer] as T
                next.getOrPut(node) { IdentityHashMap() }[deserializer] = held
                return held
            }
        }
        val made = jsonApi.decodeFromJsonElement(Reading(deserializer, this), node)
        next.getOrPut(node) { IdentityHashMap() }[deserializer] = made
        return made
    }
}

/**
 * [inner] read with each of its elements taken from [memo]: only a class the plugin generated, a
 * list or a map is read through a [Decoder] of the memo's, since another serializer may read the
 * JSON decoder itself; any other reads its node whole, still kept by the memo.
 */
private class Reading<T>(private val inner: DeserializationStrategy<T>, private val memo: Memo) : DeserializationStrategy<T> {
    override val descriptor: SerialDescriptor get() = inner.descriptor

    override fun deserialize(decoder: Decoder): T =
        if (structured(inner)) inner.deserialize(Structure(decoder, memo)) else decoder.decodeSerializableValue(inner)

    companion object {
        @OptIn(kotlinx.serialization.InternalSerializationApi::class)
        fun structured(deserializer: DeserializationStrategy<*>): Boolean =
            deserializer !is JsonTransformingSerializer<*> &&
                (deserializer is kotlinx.serialization.internal.GeneratedSerializer<*> ||
                    deserializer.descriptor.kind == StructureKind.LIST ||
                    deserializer.descriptor.kind == StructureKind.MAP)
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
        return if (node is JsonNull) null else memo.value(deserializer, node)
    }
}
