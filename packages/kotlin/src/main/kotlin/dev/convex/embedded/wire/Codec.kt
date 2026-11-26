package dev.convex.embedded.wire

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** A refusal of bytes that are not the canonical encoding of what they were read as, or of a value Convex refuses. */
class WireException(message: String) : Exception(message)

/** The failure a core reply reports. */
class WireFailure(val failure: Failure) : Exception(failure.message)

/** How a call reaches the core: its encoded request, answered by its encoded reply. */
interface Transport {
  suspend fun call(request: ByteArray): ByteArray
}

object Reply {
  /** The answer a reply carries, read by `read`, or the failure it reports thrown. */
  fun <T> read(bytes: ByteArray, read: (Reader) -> T): T {
    val input = Reader(bytes)
    if (input.tag(2) == 1) throw WireFailure(readFailure(input))
    val value = read(input)
    input.finish()
    return value
  }
}

/** The value encoding's tags, as `crates/value/src/tag.rs` declares them. */
private object Tag {
  const val NULL = 0
  const val INT64 = 1
  const val FLOAT64 = 2
  const val FALSE = 3
  const val TRUE = 4
  const val STRING = 5
  const val BYTES = 6
  const val ARRAY = 7
  const val OBJECT = 8
  const val COMMIT_TS = 9
  const val ID = 10
  const val NAN = 0x7ff8_0000_0000_0000L
}

/** A Convex value as the host holds it. A minted id is its text, `<table>|<32 hex digits>`. */
sealed interface Value {
  data object Null : Value
  data class Bool(val value: Boolean) : Value
  data class Int64(val value: Long) : Value
  data class Float64(val value: Double) : Value
  data class Str(val value: String) : Value
  class Bytes(val value: ByteArray) : Value {
    override fun equals(other: Any?): Boolean = other is Bytes && value.contentEquals(other.value)

    override fun hashCode(): Int = value.contentHashCode()

    override fun toString(): String = "Bytes(${value.size})"
  }

  data class Arr(val items: List<Value>) : Value
  data class Obj(val fields: Map<String, Value>) : Value
  data object CommitTs : Value
}

/**
 * A minted id: `<table>|<36 lowercase hex digits>`, its sixteen bytes and then two check bytes, a
 * Fletcher-16 of the table's UTF-8 and the bytes (`Minted` in `crates/value`), which the value
 * encoding writes as `Tag.ID`.
 */
private object Minted {
  const val DIGITS = 36

  /** Where the table of the id `text` spells ends, or -1 for text of any other shape or whose check fails. */
  fun split(text: String): Int {
    val split = text.length - DIGITS - 1
    if (split <= 0 || text[split] != '|') return -1
    for (index in split + 1 until text.length) {
      val code = text[index]
      if (code < '0' || (code > '9' && code < 'a') || code > 'f') return -1
    }
    if (text.indexOf('|') != split) return -1
    val check = check(text.substring(0, split), pack(text, split))
    for (index in 0 until 2) {
      val from = split + 33 + index * 2
      if ((nibble(text[from]) shl 4) or nibble(text[from + 1]) != check[index]) return -1
    }
    return split
  }

  fun text(table: String, bits: ByteArray): String {
    val check = check(table, bits)
    val digits = CharArray(DIGITS)
    for (index in 0 until 18) {
      val byte = if (index < 16) bits[index].toInt() and 0xff else check[index - 16]
      digits[index * 2] = HEX[byte ushr 4]
      digits[index * 2 + 1] = HEX[byte and 0xf]
    }
    return "$table|${String(digits)}"
  }

  fun pack(text: String, split: Int): ByteArray {
    val bits = ByteArray(16)
    for (index in 0 until 16) {
      val from = split + 1 + index * 2
      bits[index] = ((nibble(text[from]) shl 4) or nibble(text[from + 1])).toByte()
    }
    return bits
  }

  private fun check(table: String, bits: ByteArray): IntArray {
    var low = 0
    var high = 0
    for (byte in table.toByteArray(Charsets.UTF_8) + bits) {
      low = (low + (byte.toInt() and 0xff)) and 0xff
      high = (high + low) and 0xff
    }
    return intArrayOf(low, high)
  }

  private fun nibble(code: Char): Int = if (code <= '9') code - '0' else code - 'a' + 10

  private const val HEX = "0123456789abcdef"
}

/** The encoder of the call protocol (`crates/binding`): one growing buffer every value appends to. */
class Writer(capacity: Int = 64) {
  private var buffer = ByteArray(capacity)
  private var at = 0

  fun finish(): ByteArray = buffer.copyOf(at)

  /** Zeroes what was written, for an input that carried a seed (docs/spec/sync/keys.yaml, Slot). */
  fun wipe() {
    buffer.fill(0, 0, at)
  }

  private fun reserve(bytes: Int) {
    val needed = at + bytes
    if (needed <= buffer.size) return
    buffer = buffer.copyOf(maxOf(needed, buffer.size * 2))
  }

  fun byte(value: Int) {
    reserve(1)
    buffer[at++] = value.toByte()
  }

  fun bool(value: Boolean) = byte(if (value) 1 else 0)

  /** An unsigned varint of the 64 bits of `value`: minimal LEB128. */
  private fun varint(value: Long) {
    reserve(10)
    var rest = value
    while (rest.toULong() >= 0x80UL) {
      buffer[at++] = ((rest and 0x7f) or 0x80).toByte()
      rest = rest ushr 7
    }
    buffer[at++] = rest.toByte()
  }

  fun u32(value: Long) {
    if (value < 0 || value > 0xffff_ffffL) throw WireException("binding message: $value is not a 32-bit unsigned integer")
    varint(value)
  }

  fun count(value: Int) = varint(value.toLong())

  /** A signed 64-bit integer, zigzag encoded. */
  fun i64(value: Long) = varint((value shl 1) xor (value shr 63))

  fun f64(value: Double) {
    reserve(8)
    ByteBuffer.wrap(buffer, at, 8).order(ByteOrder.LITTLE_ENDIAN).putDouble(value)
    at += 8
  }

  fun bytes(value: ByteArray) {
    count(value.size)
    raw(value)
  }

  /** Bytes as they stand, with no length before them. */
  fun raw(value: ByteArray) {
    reserve(value.size)
    value.copyInto(buffer, at)
    at += value.size
  }

  fun str(value: String) = bytes(value.toByteArray(Charsets.UTF_8))

  inline fun <T> list(items: List<T>, write: (T) -> Unit) {
    count(items.size)
    for (item in items) write(item)
  }

  /** A map's entries in ascending order of their keys' UTF-8 bytes. */
  inline fun <T> map(values: Map<String, T>, write: (T) -> Unit) {
    count(values.size)
    for ((key, value) in ordered(values)) {
      str(key)
      write(value)
    }
  }

  inline fun <T> option(value: T?, write: (T) -> Unit) {
    if (value == null) {
      byte(0)
    } else {
      byte(1)
      write(value)
    }
  }

  fun <T> ordered(values: Map<String, T>): List<Map.Entry<String, T>> =
    values.entries.sortedWith { left, right -> compareUtf8(left.key, right.key) }

  /**
   * A Convex value in the one encoding `crates/value` reads: every NaN is written as one, a string
   * of a minted id's shape is written as its table and sixteen bytes, and an object's fields go
   * in ascending order.
   */
  fun value(value: Value) = nested(value, 0)

  private fun nested(value: Value, depth: Int) {
    when (value) {
      is Value.Null -> byte(Tag.NULL)
      is Value.Bool -> byte(if (value.value) Tag.TRUE else Tag.FALSE)
      is Value.Int64 -> {
        byte(Tag.INT64)
        i64(value.value)
      }
      is Value.Float64 -> {
        byte(Tag.FLOAT64)
        f64(if (value.value.isNaN()) java.lang.Double.longBitsToDouble(Tag.NAN) else value.value)
      }
      is Value.Str -> {
        val split = Minted.split(value.value)
        if (split < 0) {
          byte(Tag.STRING)
          str(value.value)
        } else {
          byte(Tag.ID)
          str(value.value.substring(0, split))
          raw(Minted.pack(value.value, split))
        }
      }
      is Value.Bytes -> {
        byte(Tag.BYTES)
        bytes(value.value)
      }
      is Value.CommitTs -> byte(Tag.COMMIT_TS)
      is Value.Arr -> {
        deeper(depth)
        byte(Tag.ARRAY)
        count(value.items.size)
        for (item in value.items) nested(item, depth + 1)
      }
      is Value.Obj -> {
        deeper(depth)
        byte(Tag.OBJECT)
        count(value.fields.size)
        for ((key, field) in ordered(value.fields)) {
          name(key)
          nested(field, depth + 1)
        }
      }
    }
  }

  private fun deeper(depth: Int) {
    if (depth >= Limits.valueNesting) throw WireException("binding message: a value nests past the depth limit")
  }

  /** A field name behind its length: Convex holds every field name to non-control ASCII. */
  private fun name(key: String) {
    count(key.length)
    reserve(key.length)
    for (character in key) {
      if (character.code >= 0x80) {
        throw WireException(
          "Field name $key has invalid character '$character': Field names can only contain non-control ASCII characters",
        )
      }
      buffer[at++] = character.code.toByte()
    }
  }

  companion object {
    /**
     * The order of the two texts' UTF-8 bytes, which is their code points' order; a lone surrogate
     * counts as the `?` `str` writes for it.
     */
    fun compareUtf8(left: String, right: String): Int {
      var a = 0
      var b = 0
      while (a < left.length && b < right.length) {
        val x = left.codePointAt(a)
        val y = right.codePointAt(b)
        val difference = written(x) - written(y)
        if (difference != 0) return difference
        a += Character.charCount(x)
        b += Character.charCount(y)
      }
      return (left.length - a) - (right.length - b)
    }

    private fun written(code: Int): Int = if (code in 0xd800..0xdfff) '?'.code else code
  }
}

/** The strict decoder of the call protocol: bytes that are not the canonical encoding are refused. */
class Reader(private val message: ByteArray) {
  private var at = 0

  private fun refuse(expected: String): Nothing =
    throw WireException("binding message: expected $expected at byte $at")

  fun finish() {
    if (at != message.size) refuse("the end of the message")
  }

  /** Everything not yet read. */
  val rest: ByteArray get() = message.copyOfRange(at, message.size)

  val done: Boolean get() = at == message.size

  fun byte(): Int {
    if (at >= message.size) refuse("a byte")
    return message[at++].toInt() and 0xff
  }

  fun bool(): Boolean {
    val byte = byte()
    if (byte > 1) refuse("a boolean")
    return byte == 1
  }

  /** An unsigned varint as `crates/value` reads one: minimal LEB128 within 64 bits. */
  private fun varint(): Long {
    var value = 0L
    for (group in 0 until 10) {
      val byte = byte()
      if (group == 9 && byte > 1) refuse("a varint within 64 bits")
      value = value or ((byte and 0x7f).toLong() shl (7 * group))
      if (byte < 0x80) {
        if (byte == 0 && group > 0) refuse("a varint without trailing zero groups")
        return value
      }
    }
    refuse("a varint within 64 bits")
  }

  fun u32(): Long {
    val value = varint()
    if (value < 0 || value > 0xffff_ffffL) refuse("a 32-bit unsigned integer")
    return value
  }

  fun count(): Int {
    val count = varint()
    if (count < 0 || count > message.size - at) refuse("a count within the message")
    return count.toInt()
  }

  fun tag(variants: Int): Int {
    val tag = varint()
    if (tag < 0 || tag >= variants) refuse("a declared variant")
    return tag.toInt()
  }

  fun i64(): Long {
    val value = varint()
    return (value ushr 1) xor -(value and 1)
  }

  fun f64(): Double {
    if (at + 8 > message.size) refuse("an 8-byte float")
    val value = ByteBuffer.wrap(message, at, 8).order(ByteOrder.LITTLE_ENDIAN).getDouble()
    at += 8
    return value
  }

  fun bytes(): ByteArray {
    val length = count()
    val slice = message.copyOfRange(at, at + length)
    at += length
    return slice
  }

  /**
   * Well-formed UTF-8 as `str::from_utf8` accepts it: no overlong form, surrogate or code point
   * past U+10FFFF. Decoded here rather than by a `CharsetDecoder`, which costs an ICU converter
   * and several buffers a string.
   */
  fun str(): String {
    val length = count()
    val start = at
    val end = start + length
    val text = CharArray(length)
    var written = 0
    while (at < end) {
      val lead = message[at].toInt() and 0xff
      if (lead < 0x80) {
        text[written++] = lead.toChar()
        at++
        continue
      }
      val follow = when (lead) {
        in 0xc2..0xdf -> 1
        in 0xe0..0xef -> 2
        in 0xf0..0xf4 -> 3
        else -> malformed(start)
      }
      if (at + follow >= end) malformed(start)
      var code = lead and (0x3f ushr follow)
      for (index in 1..follow) {
        val next = message[at + index].toInt() and 0xff
        if (next and 0xc0 != 0x80) malformed(start)
        code = (code shl 6) or (next and 0x3f)
      }
      if (code < LEAST[follow] || code > 0x10ffff || code in 0xd800..0xdfff) malformed(start)
      if (code >= 0x10000) {
        text[written++] = Character.highSurrogate(code)
        text[written++] = Character.lowSurrogate(code)
      } else {
        text[written++] = code.toChar()
      }
      at += follow + 1
    }
    return String(text, 0, written)
  }

  private companion object {
    /** The least code point each count of continuation bytes may spell. */
    val LEAST = intArrayOf(0, 0x80, 0x800, 0x10000)
  }

  private fun malformed(start: Int): Nothing {
    at = start
    refuse("UTF-8 text")
  }

  inline fun <T> list(read: () -> T): List<T> {
    val count = count()
    val values = ArrayList<T>(count)
    for (index in 0 until count) values.add(read())
    return values
  }

  /** A map whose keys stand in ascending order of their UTF-8 bytes, as a canonical encoding writes it. */
  inline fun <T> map(read: () -> T): Map<String, T> {
    val count = count()
    val values = LinkedHashMap<String, T>(count)
    var last: String? = null
    for (index in 0 until count) {
      val key = str()
      if (last != null && Writer.compareUtf8(last, key) >= 0) throw WireException("binding message: map keys in ascending order")
      last = key
      values[key] = read()
    }
    return values
  }

  inline fun <T> option(read: () -> T): T? = if (bool()) read() else null

  /** A Convex value in the one encoding `crates/value` writes. */
  fun value(): Value = nested(0)

  private fun nested(depth: Int): Value {
    val start = at
    return when (val tag = byte()) {
      Tag.NULL -> Value.Null
      Tag.INT64 -> Value.Int64(i64())
      Tag.FLOAT64 -> {
        val at = this.at
        val value = f64()
        if (value.isNaN() && java.lang.Double.doubleToRawLongBits(value) != Tag.NAN) {
          this.at = at
          refuse("a canonical NaN")
        }
        Value.Float64(value)
      }
      Tag.FALSE -> Value.Bool(false)
      Tag.TRUE -> Value.Bool(true)
      Tag.STRING -> {
        val text = str()
        if (Minted.split(text) >= 0) {
          at = start
          refuse("a minted id behind its own tag")
        }
        Value.Str(text)
      }
      Tag.ID -> {
        val table = str()
        if (table.isEmpty() || table.contains('|')) refuse("a minted id's table")
        val bits = ByteArray(16)
        if (at + 16 > message.size) refuse("sixteen bytes of an id")
        message.copyInto(bits, 0, at, at + 16)
        at += 16
        Value.Str(Minted.text(table, bits))
      }
      Tag.BYTES -> Value.Bytes(bytes())
      Tag.ARRAY, Tag.OBJECT -> {
        if (depth >= Limits.valueNesting) {
          at = start
          refuse("a value nested within the depth limit")
        }
        if (tag == Tag.ARRAY) {
          Value.Arr(list { nested(depth + 1) })
        } else {
          Value.Obj(fields(depth))
        }
      }
      Tag.COMMIT_TS -> Value.CommitTs
      else -> {
        at = start
        refuse("a value tag")
      }
    }
  }

  private fun fields(depth: Int): Map<String, Value> {
    val count = count()
    val values = LinkedHashMap<String, Value>(count)
    var last: String? = null
    for (index in 0 until count) {
      val key = name()
      if (last != null && last >= key) refuse("map keys in ascending order")
      last = key
      values[key] = nested(depth + 1)
    }
    return values
  }

  /** A field name: non-control ASCII, so its code units are its bytes. */
  private fun name(): String {
    val length = count()
    val text = StringBuilder(length)
    for (index in 0 until length) {
      val byte = message[at + index].toInt() and 0xff
      if (byte >= 0x80) refuse("a field name in ASCII")
      text.append(byte.toChar())
    }
    at += length
    return text.toString()
  }
}
