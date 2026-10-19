package dev.convex.embedded.wire

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Base64
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Convex JSON: the text form of a Convex value, in which a 64-bit integer, a special float and bytes are tagged. */
object ConvexJson {
  fun value(json: JsonElement): Value =
    when (json) {
      is JsonNull -> Value.Null
      is JsonArray -> Value.Arr(json.map { value(it) })
      is JsonObject -> obj(json)
      is JsonPrimitive ->
        when {
          json.isString -> Value.Str(json.content)
          json.content == "true" -> Value.Bool(true)
          json.content == "false" -> Value.Bool(false)
          else -> Value.Float64(json.content.toDouble())
        }
    }

  fun json(value: Value): JsonElement =
    when (value) {
      is Value.Null -> JsonNull
      is Value.Bool -> JsonPrimitive(value.value)
      is Value.Int64 -> tagged("\$integer", le(value.value))
      is Value.Float64 ->
        if (value.value.isFinite() && !(value.value == 0.0 && 1.0 / value.value < 0)) {
          JsonPrimitive(value.value)
        } else {
          tagged("\$float", le(java.lang.Double.doubleToRawLongBits(value.value)))
        }
      is Value.Str -> JsonPrimitive(value.value)
      is Value.Bytes -> tagged("\$bytes", value.value)
      is Value.Arr -> JsonArray(value.items.map { json(it) })
      is Value.Obj -> JsonObject(value.fields.mapValues { json(it.value) })
      is Value.CommitTs -> throw WireException("a commit timestamp has no JSON form")
    }

  private fun obj(json: JsonObject): Value {
    if (json.size == 1) {
      val (key, inner) = json.entries.first()
      if (key.startsWith("\$")) return tagged(key, inner)
    }
    val fields = LinkedHashMap<String, Value>(json.size)
    for ((key, field) in json) {
      if (key.startsWith("\$")) throw WireException("Field name $key starts with a '\$', which is reserved.")
      fields[key] = value(field)
    }
    return Value.Obj(fields)
  }

  private fun tagged(key: String, inner: JsonElement): Value {
    val text = (inner as? JsonPrimitive)?.takeIf { it.isString }?.content
      ?: throw WireException("$key holds no base64 text")
    val bytes = Base64.getDecoder().decode(text)
    return when (key) {
      "\$integer" -> Value.Int64(long(bytes))
      "\$float" -> Value.Float64(java.lang.Double.longBitsToDouble(long(bytes)))
      "\$bytes" -> Value.Bytes(bytes)
      else -> throw WireException("Field name $key starts with a '\$', which is reserved.")
    }
  }

  private fun tagged(key: String, bytes: ByteArray): JsonElement =
    JsonObject(mapOf(key to JsonPrimitive(Base64.getEncoder().encodeToString(bytes))))

  private fun le(value: Long): ByteArray =
    ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(value).array()

  private fun long(bytes: ByteArray): Long {
    if (bytes.size != 8) throw WireException("an eight-byte number holds ${bytes.size} bytes")
    return ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).getLong()
  }
}
