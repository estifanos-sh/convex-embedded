package dev.convex.android

import dev.convex.embedded.wire.Limits
import dev.convex.embedded.wire.WatchEdit
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Base64
import java.util.Collections
import java.util.IdentityHashMap
import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.descriptors.StructureKind
import kotlinx.serialization.encoding.CompositeDecoder
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonDecoder
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.JsonUnquotedLiteral
import kotlinx.serialization.json.jsonPrimitive

internal fun tree(utf8: ByteArray): JsonElement = Parse(utf8).root()

/** The tree of the value `encoded` holds in the one encoding `crates/value` writes. */
internal fun values(encoded: ByteArray): JsonElement = Values(encoded).root()

/**
 * Reads the value encoding straight into the tree [tree] reads from the Convex JSON
 * `storage::json::write` spells for it, so an answer reaches the application's decoder with no
 * JSON between them; objects at a depth share names, as [Parse]'s do.
 */
private class Values(private val bytes: ByteArray) {
    private var at = 0
    private val names = ArrayList<Array<String>>()

    fun root(): JsonElement {
        val node = value(0)
        if (at != bytes.size) throw unparsed()
        return node
    }

    private fun byte(): Int {
        if (at >= bytes.size) throw unparsed()
        return bytes[at++].toInt() and 0xff
    }

    private fun varint(): Long {
        var value = 0L
        var shift = 0
        while (true) {
            val byte = byte()
            if (shift >= 64) throw unparsed()
            value = value or ((byte and 0x7f).toLong() shl shift)
            if (byte < 0x80) return value
            shift += 7
        }
    }

    /** A length, which counts bytes still to come. */
    private fun count(): Int {
        val count = varint()
        if (count < 0 || count > bytes.size - at) throw unparsed()
        return count.toInt()
    }

    private fun text(length: Int): String {
        at += length
        return String(bytes, at - length, length, Charsets.UTF_8)
    }

    private fun base64(from: Int, length: Int): JsonPrimitive =
        JsonPrimitive(Base64.getEncoder().encodeToString(bytes.copyOfRange(from, from + length)))

    @OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)
    private fun value(depth: Int): JsonElement = when (byte()) {
        NULL -> JsonNull
        INT64 -> {
            val zigzag = varint()
            val value = (zigzag ushr 1) xor -(zigzag and 1)
            tagged(INTEGER, Base64.getEncoder().encodeToString(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(value).array()))
        }
        FLOAT64 -> {
            if (at + 8 > bytes.size) throw unparsed()
            val bits = ByteBuffer.wrap(bytes, at, 8).order(ByteOrder.LITTLE_ENDIAN).getLong()
            val value = Double.fromBits(bits)
            at += 8
            if (value.isNaN() && bits != NAN) throw unparsed()
            if (value.isFinite() && bits != NEGATIVE_ZERO) JsonUnquotedLiteral(spelled(value)) else JsonObject(Fields(FLOAT, arrayOf<JsonElement>(base64(at - 8, 8))))
        }
        FALSE -> FALSE_NODE
        TRUE -> TRUE_NODE
        STRING -> JsonPrimitive(text(count()))
        ID -> JsonPrimitive(minted())
        BYTES -> {
            val length = count()
            at += length
            JsonObject(Fields(BYTES_NAME, arrayOf<JsonElement>(base64(at - length, length))))
        }
        COMMIT_TS -> JsonObject(Fields(COMMIT_TS_NAME, arrayOf<JsonElement>(JsonNull)))
        ARRAY -> {
            if (depth >= Limits.valueNesting) throw unparsed()
            val count = count()
            JsonArray(Array(count) { value(depth + 1) }.asList())
        }
        OBJECT -> fields(depth)
        else -> throw unparsed()
    }

    private fun tagged(name: Array<String>, text: String): JsonObject = JsonObject(Fields(name, arrayOf<JsonElement>(JsonPrimitive(text))))

    private fun fields(depth: Int): JsonObject {
        if (depth >= Limits.valueNesting) throw unparsed()
        val count = count()
        while (names.size <= depth) names.add(emptyArray())
        val last = names[depth]
        var named: Array<String>? = null
        val nodes = Array<JsonElement>(count) { JsonNull }
        for (index in 0 until count) {
            val held = last.getOrNull(index)
            val key = key(held)
            if (named == null && key !== held) named = Array(count) { if (it < index) last[it] else "" }
            if (named != null) {
                if (index > 0 && order(named[index - 1], key) >= 0) throw unparsed()
                named[index] = key
            }
            nodes[index] = value(depth + 1)
        }
        val shared = named ?: if (count == last.size) last else last.copyOfRange(0, count)
        names[depth] = shared
        return JsonObject(Fields(shared, nodes))
    }

    /** A field's name, [same] itself where the bytes spell it, as only an ASCII name's can. */
    private fun key(same: String?): String {
        val length = count()
        if (same != null && same.length == length) {
            var index = 0
            while (index < length && same[index] < '\u0080' && bytes[at + index].toInt() == same[index].code) index++
            if (index == length) {
                at += length
                return same
            }
        }
        return text(length)
    }

    /** The text of a minted id (`Minted` in `crates/value`): its table, `|`, its sixteen bytes' digits, then a Fletcher-16 of the table and the bytes, low first. */
    private fun minted(): String {
        val length = count()
        if (length == 0 || length + 16 > bytes.size - at) throw unparsed()
        val out = StringBuilder(length + 37)
        var low = 0
        var high = 0
        for (index in at until at + length) {
            low = (low + (bytes[index].toInt() and 0xff)) and 0xff
            high = (high + low) and 0xff
        }
        out.append(text(length)).append('|')
        repeat(16) {
            val byte = bytes[at++].toInt() and 0xff
            low = (low + byte) and 0xff
            high = (high + low) and 0xff
            out.append(HEX[byte ushr 4]).append(HEX[byte and 0xf])
        }
        out.append(HEX[low ushr 4]).append(HEX[low and 0xf]).append(HEX[high ushr 4]).append(HEX[high and 0xf])
        return out.toString()
    }

    private companion object {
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
        const val NEGATIVE_ZERO = Long.MIN_VALUE
        val INTEGER = arrayOf("\$integer")
        val FLOAT = arrayOf("\$float")
        val BYTES_NAME = arrayOf("\$bytes")
        val COMMIT_TS_NAME = arrayOf("\$commitTs")
        val TRUE_NODE = JsonPrimitive(true)
        val FALSE_NODE = JsonPrimitive(false)
    }
}

/**
 * `value`, finite and not negative zero, as JavaScript's `Number.prototype.toString` spells it and
 * `storage::json::number` writes it: an integral value below 2^53 its digits, any other the digits
 * [Double.toString] writes, placed by ECMA-262's Number::toString.
 */
private fun spelled(value: Double): String {
    val magnitude = Math.abs(value)
    if (magnitude < 9007199254740992.0 && magnitude == Math.floor(magnitude)) return value.toLong().toString()
    val written = magnitude.toString()
    val digits = StringBuilder(24)
    var whole = 0
    var leading = 0
    var exponent = 0
    var sign = 1
    var fraction = false
    var scaled = false
    for (char in written) {
        when {
            char == '.' -> fraction = true
            char == 'E' -> scaled = true
            char == '-' -> sign = -1
            scaled -> exponent = exponent * 10 + (char - '0')
            else -> {
                if (!fraction) whole++
                if (digits.isEmpty() && char == '0') leading++ else digits.append(char)
            }
        }
    }
    while (digits.isNotEmpty() && digits[digits.length - 1] == '0') digits.setLength(digits.length - 1)
    val k = digits.length
    val n = whole + sign * exponent - leading
    val out = StringBuilder(k + 8)
    if (value < 0) out.append('-')
    when {
        n in k..21 -> {
            out.append(digits)
            repeat(n - k) { out.append('0') }
        }
        n in 1..21 -> out.append(digits, 0, n).append('.').append(digits, n, k)
        n in -5..0 -> {
            out.append("0.")
            repeat(-n) { out.append('0') }
            out.append(digits)
        }
        else -> {
            val e = n - 1
            out.append(digits[0])
            if (k > 1) out.append('.').append(digits, 1, k)
            out.append('e').append(if (e < 0) '-' else '+').append(Math.abs(e))
        }
    }
    return out.toString()
}

/** Reads JSON as kotlinx does; objects at a depth share names, and a field spelled as the last object's there shares its node. */
private class Parse(private val text: ByteArray) {
    private var at = 0
    private var held = Array<JsonElement>(16) { JsonNull }
    private var keys = Array(16) { "" }
    private var top = 0
    private var starts = IntArray(8)
    private var objects = BooleanArray(8)
    private var pending = Array(8) { "" }
    private var depth = 0
    private var slash = -1
    private val names = ArrayList<Array<String>>()
    private val lasts = ArrayList<Array<JsonElement>>()
    private val escaped = StringBuilder()

    fun root(): JsonElement {
        while (true) {
            var value = when (next()) {
                '{' -> if (open(true, '}')) close() else { key(); continue }
                '[' -> if (open(false, ']')) close() else continue
                '"' -> string()
                else -> literal(at - 1)
            }
            while (true) {
                if (depth == 0) {
                    if (skip() < text.size) throw unparsed()
                    return value
                }
                push(value)
                val closing = if (objects[depth - 1]) '}' else ']'
                when (next()) {
                    ',' -> {
                        if (objects[depth - 1]) key()
                        break
                    }
                    closing -> value = close()
                    else -> throw unparsed()
                }
            }
        }
    }

    private fun char(index: Int): Char = (text[index].toInt() and 0xff).toChar()

    private fun skip(): Int {
        while (at < text.size) {
            val char = char(at)
            if (char != ' ' && char != '\n' && char != '\r' && char != '\t') break
            at++
        }
        return at
    }

    private fun next(): Char {
        if (skip() == text.size) throw unparsed()
        return char(at++)
    }

    private fun open(keyed: Boolean, end: Char): Boolean {
        if (depth == starts.size) {
            starts = starts.copyOf(depth * 2)
            objects = objects.copyOf(depth * 2)
            pending = Array(depth * 2) { pending.getOrElse(it) { "" } }
        }
        if (names.size == depth) {
            names.add(emptyArray())
            lasts.add(emptyArray())
        }
        starts[depth] = top
        objects[depth] = keyed
        depth++
        if (skip() < text.size && char(at) == end) {
            at++
            return true
        }
        return false
    }

    private fun key() {
        if (next() != '"') throw unparsed()
        pending[depth - 1] = text(names[depth - 1].getOrNull(top - starts[depth - 1]))
        if (next() != ':') throw unparsed()
    }

    private fun push(value: JsonElement) {
        if (top == held.size) {
            held = Array(top * 2) { held.getOrElse(it) { JsonNull } }
            keys = Array(top * 2) { keys.getOrElse(it) { "" } }
        }
        held[top] = value
        if (objects[depth - 1]) keys[top] = pending[depth - 1]
        top++
    }

    private fun close(): JsonElement {
        val level = depth - 1
        val start = starts[level]
        val count = top - start
        top = start
        depth = level
        if (!objects[level]) return JsonArray(Array(count) { held[start + it] }.asList())
        val last = names[level]
        var shared = last.size == count
        for (index in 0 until count) if (shared && keys[start + index] != last[index]) shared = false
        val nodes = Array(count) { held[start + it] }
        if (!shared) {
            val named = Array(count) { keys[start + it] }
            if ((1 until count).any { order(named[it - 1], named[it]) >= 0 }) throw unparsed()
            names[level] = named
        }
        lasts[level] = nodes
        return JsonObject(Fields(names[level], nodes))
    }

    private fun sibling(): JsonPrimitive? {
        if (depth == 0 || !objects[depth - 1]) return null
        val level = depth - 1
        val index = top - starts[level]
        if (names[level].getOrNull(index) !== pending[level]) return null
        return lasts[level][index] as? JsonPrimitive
    }

    private fun string(): JsonPrimitive {
        val last = sibling()?.takeIf { it.isString }
        val content = text(last?.content)
        return if (last != null && content === last.content) last else JsonPrimitive(content)
    }

    private fun text(same: String?): String {
        val from = at
        if (same != null) {
            val end = from + same.length
            if (end < text.size && char(end) == '"' && spells(same, from) && slash(from) > end && same.indexOf('"') < 0) {
                at = end + 1
                return same
            }
        }
        val end = find('"', from)
        if (end == text.size) throw unparsed()
        if (slash(from) < end) return escapes(from)
        at = end + 1
        return String(text, from, end - from, Charsets.UTF_8)
    }

    private fun find(char: Char, from: Int): Int {
        var index = from
        while (index < text.size && char(index) != char) index++
        return index
    }

    /** The first backslash at or after `from`, its search resumed where the last ended. */
    private fun slash(from: Int): Int {
        if (slash < from) slash = find('\\', from)
        return slash
    }

    private fun escapes(from: Int): String {
        escaped.setLength(0)
        var start = from
        while (true) {
            if (at == text.size) throw unparsed()
            when (char(at)) {
                '"' -> {
                    escaped.append(String(text, start, at++ - start, Charsets.UTF_8))
                    return escaped.toString()
                }
                '\\' -> {
                    escaped.append(String(text, start, at - start, Charsets.UTF_8))
                    if (at + 1 == text.size) throw unparsed()
                    val char = char(at + 1)
                    if (char == 'u') {
                        if (at + 6 >= text.size) throw unparsed()
                        escaped.append(((hex(at + 2) shl 12) + (hex(at + 3) shl 8) + (hex(at + 4) shl 4) + hex(at + 5)).toChar())
                        at += 6
                    } else {
                        escaped.append(
                            when (char) {
                                '"', '\\', '/' -> char
                                'b' -> '\b'
                                'f' -> '\u000C'
                                'n' -> '\n'
                                'r' -> '\r'
                                't' -> '\t'
                                else -> throw unparsed()
                            },
                        )
                        at += 2
                    }
                    start = at
                }
                else -> at++
            }
        }
    }

    private fun hex(index: Int): Int = when (val char = char(index)) {
        in '0'..'9' -> char - '0'
        in 'a'..'f' -> char - 'a' + 10
        in 'A'..'F' -> char - 'A' + 10
        else -> throw unparsed()
    }

    @OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)
    private fun literal(from: Int): JsonPrimitive {
        at = from
        while (at < text.size && bare(char(at))) at++
        val length = at - from
        if (length == 0) throw unparsed()
        if (spelled("null", from, length)) return JsonNull
        if (spelled("true", from, length)) return TRUE
        if (spelled("false", from, length)) return FALSE
        val last = sibling()?.takeIf { !it.isString }
        if (last != null && spelled(last.content, from, length)) return last
        return JsonUnquotedLiteral(String(text, from, length, Charsets.UTF_8))
    }

    private fun spelled(word: String, from: Int, length: Int): Boolean = word.length == length && spells(word, from)

    /** Whether the bytes at `from` spell `word`, each char a byte, as only an ASCII word can. */
    private fun spells(word: String, from: Int): Boolean {
        val last = word.length - 1
        if (last >= 0 && !spells(word[last], from + last)) return false
        for (index in 0 until last) if (!spells(word[index], from + index)) return false
        return true
    }

    private fun spells(char: Char, index: Int): Boolean = char < '\u0080' && char(index) == char

    /** What kotlinx's lexer reads as one unquoted literal. */
    private fun bare(char: Char): Boolean =
        char.code >= 0x7e || char > ' ' && char != '"' && char != '\\' && char != ',' && char != ':' &&
            char != '{' && char != '}' && char != '[' && char != ']'

    private companion object {
        val TRUE = JsonPrimitive(true)
        val FALSE = JsonPrimitive(false)
    }
}

private fun unparsed(): ClientException = ClientException.EmbeddedException(
    "the core's JSON does not parse", EmbeddedErrorCode.INVARIANT, null)

private fun order(a: String, b: String): Int {
    for (i in 0 until minOf(a.length, b.length)) {
        val x = a[i]
        val y = b[i]
        if (x != y) return if (x < '\uD800' || y < '\uD800') x - y else unit(x) - unit(y)
    }
    return a.length - b.length
}

private fun unit(char: Char): Int = if (char >= '\uE000') char.code - 0x800 else char.code + 0x2000

private fun Array<String>.find(key: String): Int {
    var low = 0
    var high = size - 1
    while (low <= high) {
        val middle = (low + high) ushr 1
        val above = order(this[middle], key)
        if (above < 0) low = middle + 1 else if (above > 0) high = middle - 1 else return middle
    }
    return -(low + 1)
}

/** An object's fields in Convex's order, ascending UTF-8, which `order` searches by. */
private class Fields(val names: Array<String>, val nodes: Array<JsonElement>) : Map<String, JsonElement> {
    override val size: Int get() = names.size

    override fun isEmpty(): Boolean = names.isEmpty()

    override val entries: Set<Map.Entry<String, JsonElement>>
        get() = object : AbstractSet<Map.Entry<String, JsonElement>>() {
            override val size: Int get() = names.size

            override fun iterator(): Iterator<Map.Entry<String, JsonElement>> =
                names.indices.asSequence().map { java.util.AbstractMap.SimpleImmutableEntry(names[it], nodes[it]) }.iterator()
        }

    override val keys: Set<String> get() = Keys(this)

    override val values: Collection<JsonElement> get() = nodes.asList()

    override fun containsKey(key: String): Boolean = names.find(key) >= 0

    override fun containsValue(value: JsonElement): Boolean = value in nodes

    override fun get(key: String): JsonElement? = names.find(key).let { if (it >= 0) nodes[it] else null }

    override fun equals(other: Any?): Boolean =
        other is Map<*, *> && other.size == size && names.indices.all { other[names[it]] == nodes[it] }

    override fun hashCode(): Int = names.indices.sumOf { names[it].hashCode() xor nodes[it].hashCode() }

    override fun toString(): String = entries.joinToString(", ", "{", "}")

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

/**
 * What one landing wrote (docs/spec/queries/watches.yaml, Shared): a container is copied the first
 * time an edit touches it, keyed by identity, and written in place after; an array it splices is
 * built once, left to right, across every splice the core addresses to it, each in the positions
 * the ones before it leave. [replaced] and [removed] are what a [Memo] is told, once per subscriber.
 */
internal class Applied {
    private class Cursor(val source: List<JsonElement>) {
        var next = 0
    }

    private val written: MutableSet<JsonElement> = Collections.newSetFromMap(IdentityHashMap())
    private val lists = IdentityHashMap<JsonArray, ArrayList<JsonElement>>()
    private val cursors = IdentityHashMap<JsonArray, Cursor>()
    val replaced = ArrayList<Pair<JsonElement, JsonElement>>()
    val removed = ArrayList<JsonElement>()
    private val texts = LinkedHashMap<List<String>, StringBuilder>()

    /** The work counted: containers made, and references placed in them. */
    var containers = 0
        private set
    var references = 0
        private set

    /** Characters a text edit copied or built, apart from the ones it addresses. */
    var units = 0
        private set

    fun apply(root: JsonElement, edits: List<WatchEdit>, puts: JsonArray): JsonElement {
        var next = 0
        fun take(count: Int): List<JsonElement> {
            if (next + count > puts.size) throw unlanded()
            next += count
            return puts.subList(next - count, next)
        }
        var node = root
        for (edit in edits) {
            if (edit !is WatchEdit.Text) node = land(node)
            node = when (edit) {
                is WatchEdit.Set -> {
                    val put = take(1)[0]
                    node.edited(edit.path, 0, false) { gone(it); put }
                }
                is WatchEdit.Remove -> node.edited(edit.path, 0, false) { gone(it); null }
                is WatchEdit.Splice -> {
                    val put = take(edit.put.toInt())
                    node.edited(edit.path, 0, true) { splice(it, edit.at.toInt(), edit.cut.toInt(), put) }
                }
                is WatchEdit.Text -> {
                    val text = texts.getOrPut(edit.path) { held(node, edit.path) }
                    val (at, end) = edit.at.toInt() to (edit.at + edit.cut).toInt()
                    if (end > text.length) throw unlanded()
                    text.replace(at, end, edit.put)
                    units += edit.put.length
                    node
                }
            }
        }
        node = land(node)
        for ((built, cursor) in cursors) place(lists.getValue(built), cursor, Int.MAX_VALUE)
        cursors.clear()
        return node
    }

    /** The string at [path], copied once into a builder the run of text edits to it edits in place. */
    private fun held(root: JsonElement, path: List<String>): StringBuilder {
        var found: StringBuilder? = null
        root.edited(path, 0, true) { held ->
            val text = (held as? JsonPrimitive)?.takeIf { it.isString }?.content ?: throw unlanded()
            found = StringBuilder(text)
            units += text.length
            held
        }
        return found ?: throw unlanded()
    }

    /** Writes each string a run of text edits built, once, before an edit that may move it. */
    private fun land(root: JsonElement): JsonElement {
        var node = root
        for ((path, text) in texts) {
            units += text.length
            node = node.edited(path, 0, true) { JsonPrimitive(text.toString()) }
        }
        texts.clear()
        return node
    }

    private fun gone(node: JsonElement?) {
        if (node != null) removed.add(node)
    }

    private fun JsonElement.edited(path: List<String>, depth: Int, whole: Boolean, change: (JsonElement?) -> JsonElement?): JsonElement {
        if (depth == path.size) return if (whole) change(this) ?: throw unlanded() else throw unlanded()
        val key = path[depth]
        val last = depth == path.size - 1 && !whole
        return when (this) {
            is JsonObject -> {
                val owner = writable(this)
                val fields = owner.fields
                val held = fields[key]
                val next = if (last) change(held) else (held ?: throw unlanded()).edited(path, depth + 1, whole, change)
                val at = fields.names.find(key)
                when {
                    at >= 0 && next != null -> {
                        fields.nodes[at] = next
                        owner
                    }
                    at < 0 && next == null -> owner
                    else -> JsonObject(fields.with(key, next)).also {
                        written.add(it)
                        replaced.add(owner to it)
                    }
                }
            }
            is JsonArray -> {
                val index = key.toIntOrNull() ?: throw unlanded()
                val owner = writable(this, index)
                val items = lists.getValue(owner)
                if (index !in items.indices) throw unlanded()
                items[index] = if (last) change(items[index]) ?: throw unlanded() else items[index].edited(path, depth + 1, whole, change)
                owner
            }
            else -> throw unlanded()
        }
    }

    private fun writable(node: JsonObject): JsonObject {
        if (node in written) return node
        val fields = node.fields
        return JsonObject(Fields(fields.names, fields.nodes.copyOf())).also {
            written.add(it)
            replaced.add(node to it)
            containers++
            references += fields.size
        }
    }

    private fun writable(node: JsonArray, reaching: Int): JsonArray {
        cursors[node]?.let {
            place(lists.getValue(node), it, reaching)
            return node
        }
        if (lists.containsKey(node)) return node
        val items = ArrayList(node)
        return JsonArray(items).also {
            lists[it] = items
            replaced.add(node to it)
            containers++
            references += items.size
        }
    }

    private fun splice(node: JsonElement?, at: Int, cut: Int, put: List<JsonElement>): JsonElement {
        val array = node as? JsonArray ?: throw unlanded()
        val held = cursors[array]
        val built: JsonArray
        val cursor: Cursor
        val items: ArrayList<JsonElement>
        if (held != null) {
            built = array
            cursor = held
            items = lists.getValue(array)
        } else {
            items = ArrayList(array.size + put.size)
            built = JsonArray(items)
            cursor = Cursor(array)
            lists[built] = items
            cursors[built] = cursor
            replaced.add(array to built)
            containers++
        }
        var tail: List<JsonElement> = emptyList()
        var gone = 0
        if (at < items.size) {
            val moved = ArrayList(items.subList(at, items.size))
            items.subList(at, items.size).clear()
            gone = minOf(cut, moved.size)
            for (index in 0 until gone) removed.add(moved[index])
            tail = moved.subList(gone, moved.size)
            references += tail.size
        } else {
            place(items, cursor, at - 1)
            if (items.size != at) throw unlanded()
        }
        val end = cursor.next + cut - gone
        if (end > cursor.source.size) throw unlanded()
        for (index in cursor.next until end) removed.add(cursor.source[index])
        cursor.next = end
        items.addAll(put)
        items.addAll(tail)
        references += put.size
        return built
    }

    private fun place(items: ArrayList<JsonElement>, cursor: Cursor, index: Int) {
        while (items.size <= index && cursor.next < cursor.source.size) {
            items.add(cursor.source[cursor.next++])
            references++
        }
    }
}

internal fun unlanded(): ClientException = ClientException.EmbeddedException(
    "the core's watch edits do not land over the value the subscription holds", EmbeddedErrorCode.INVARIANT, null)

private val JsonObject.flat: Boolean
    get() = fields.nodes.none { it is JsonObject || it is JsonArray }

internal class Memo {
    private val made = IdentityHashMap<DeserializationStrategy<*>, IdentityHashMap<JsonElement, Any>>()
    private val elements = IdentityHashMap<DeserializationStrategy<*>, DeserializationStrategy<*>>()
    private val was = IdentityHashMap<JsonElement, JsonElement>()
    private val replaced = ArrayList<JsonElement>()
    private val removed = ArrayList<JsonElement>()

    fun replaced(old: JsonElement, new: JsonElement) {
        if (made.isEmpty()) return
        was[new] = old
        replaced.add(old)
    }

    fun replay(landing: Applied) {
        for ((old, new) in landing.replaced) replaced(old, new)
        for (node in landing.removed) removed(node)
    }

    fun removed(node: JsonElement?) {
        if (made.isNotEmpty() && (node is JsonObject || node is JsonArray)) removed.add(node)
    }

    fun <T> decode(deserializer: DeserializationStrategy<T>, tree: JsonElement): T {
        try {
            return value(deserializer, tree)
        } finally {
            for (node in replaced) for (values in made.values) values.remove(node)
            for (node in removed) forget(node)
            replaced.clear()
            removed.clear()
            was.clear()
        }
    }

    private fun forget(node: JsonElement) {
        when (node) {
            is JsonObject -> {
                for (values in made.values) values.remove(node)
                node.fields.nodes.forEach(::forget)
            }
            is JsonArray -> {
                for (values in made.values) values.remove(node)
                node.forEach(::forget)
            }
            else -> {}
        }
    }

    @Suppress("UNCHECKED_CAST")
    fun <T> value(deserializer: DeserializationStrategy<T>, node: JsonElement): T {
        if (node !is JsonObject && node !is JsonArray) return jsonApi.decodeFromJsonElement(deserializer, node)
        val held = held(deserializer, node)
        if (held !== Unmade) return held as T
        val reading = Memoizer(deserializer, this)
        return kept(node, deserializer, jsonApi.decodeFromJsonElement(reading, node), reading.element)
    }

    private fun <T> unkept(deserializer: DeserializationStrategy<T>, node: JsonObject): T =
        jsonApi.decodeFromJsonElement(if (node.flat) deserializer else Memoizer(deserializer, this), node)

    fun held(deserializer: DeserializationStrategy<*>, node: JsonElement): Any? {
        val values = made[deserializer] ?: return Unmade
        val held = values[node] ?: spliced(deserializer, values, node)?.also { values[node] = it } ?: return Unmade
        return if (held === Null) null else held
    }

    fun <T> kept(node: JsonElement, deserializer: DeserializationStrategy<T>, value: T, element: DeserializationStrategy<*>?): T {
        made.getOrPut(deserializer) { IdentityHashMap() }[node] = value ?: Null
        if (element != null && node is JsonArray) elements[deserializer] = element
        return value
    }

    private fun spliced(deserializer: DeserializationStrategy<*>, values: IdentityHashMap<JsonElement, Any>, node: JsonElement): ArrayList<*>? {
        if (node !is JsonArray) return null
        var prior = was[node]
        while (prior != null && !values.containsKey(prior)) prior = was[prior]
        val before = prior?.let { values[it] } as? ArrayList<*> ?: return null
        val element = elements[deserializer]
        if (element == null || before.javaClass != ArrayList::class.java) return null
        if (prior !is JsonArray || before.size != prior.size) return null
        val shorter = minOf(prior.size, node.size)
        var head = 0
        while (head < shorter && prior[head] === node[head]) head++
        var tail = 0
        while (tail < shorter - head && prior[prior.size - 1 - tail] === node[node.size - 1 - tail]) tail++
        val moved = IdentityHashMap<JsonElement, Any?>()
        for (at in head until prior.size - tail) moved[prior[at]] = before[at]
        val middle = (head until node.size - tail).map { at ->
            val item = node[at]
            if (moved.containsKey(item)) moved[item] else if (item is JsonObject) unkept(element, item) else value(element, item)
        }
        val items = ArrayList<Any?>(before)
        if (prior.size == node.size) {
            middle.forEachIndexed { at, item -> items[head + at] = item }
        } else {
            items.subList(head, prior.size - tail).clear()
            items.addAll(head, middle)
        }
        return items
    }

    private object Null

    object Unmade
}

/** Only a plugin-generated class or a collection reads through [Structure]: any other may cast its decoder to `JsonDecoder`. */
private class Memoizer<T>(private val inner: DeserializationStrategy<T>, val memo: Memo) : DeserializationStrategy<T> {
    var element: DeserializationStrategy<*>? = null

    /** A list [Memo] splices by position, its object items kept by none of their own (docs/spec/queries/watches.yaml, Shared). */
    @OptIn(kotlinx.serialization.InternalSerializationApi::class)
    val listed: Boolean
        get() = inner is kotlinx.serialization.internal.AbstractCollectionSerializer<*, *, *> &&
            inner.descriptor.serialName == "kotlin.collections.ArrayList"

    override val descriptor: SerialDescriptor get() = inner.descriptor

    override fun deserialize(decoder: Decoder): T =
        if (structured(inner)) inner.deserialize(Structure(decoder, this)) else decoder.decodeSerializableValue(inner)

    companion object {
        @OptIn(kotlinx.serialization.InternalSerializationApi::class)
        fun structured(deserializer: DeserializationStrategy<*>): Boolean =
            deserializer is kotlinx.serialization.internal.GeneratedSerializer<*> ||
                deserializer is kotlinx.serialization.internal.AbstractCollectionSerializer<*, *, *>
    }
}

private class Structure(private val decoder: Decoder, private val reading: Memoizer<*>) : Decoder by decoder {
    override fun beginStructure(descriptor: SerialDescriptor): CompositeDecoder =
        Elements(decoder.beginStructure(descriptor), reading, (decoder as? JsonDecoder)?.decodeJsonElement())
}

private class Elements(
    private val composite: CompositeDecoder,
    private val reading: Memoizer<*>,
    private val container: JsonElement?,
) : CompositeDecoder by composite {
    private val listed = container is JsonArray && reading.listed

    override fun <T> decodeSerializableElement(
        descriptor: SerialDescriptor,
        index: Int,
        deserializer: DeserializationStrategy<T>,
        previousValue: T?,
    ): T = element(descriptor, index, deserializer, previousValue, node(descriptor, index))

    @OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)
    override fun <T : Any> decodeNullableSerializableElement(
        descriptor: SerialDescriptor,
        index: Int,
        deserializer: DeserializationStrategy<T?>,
        previousValue: T?,
    ): T? {
        val node = node(descriptor, index)
        return if (node is JsonNull && !deserializer.descriptor.isNullable) null else element(descriptor, index, deserializer, previousValue, node)
    }

    @Suppress("UNCHECKED_CAST")
    private fun <T> element(descriptor: SerialDescriptor, index: Int, deserializer: DeserializationStrategy<T>, previousValue: T?, node: JsonElement): T {
        reading.element = deserializer
        if (node !is JsonObject && node !is JsonArray) return composite.decodeSerializableElement(descriptor, index, deserializer, previousValue)
        val flat = node is JsonObject && node.flat
        if (listed && node is JsonObject) return composite.decodeSerializableElement(descriptor, index, if (flat) deserializer else Memoizer(deserializer, reading.memo))
        val held = reading.memo.held(deserializer, node)
        if (held !== Memo.Unmade) return held as T
        if (flat) return reading.memo.kept(node, deserializer, composite.decodeSerializableElement(descriptor, index, deserializer), null)
        val inner = Memoizer(deserializer, reading.memo)
        return reading.memo.kept(node, deserializer, composite.decodeSerializableElement(descriptor, index, inner), inner.element)
    }

    /** The node kotlinx's `JsonTreeDecoder.elementName` finds at `index`, or the decoder's own answer. */
    private fun node(descriptor: SerialDescriptor, index: Int): JsonElement = when {
        container is JsonArray -> container.getOrNull(index)
        container !is JsonObject -> null
        descriptor.kind == StructureKind.CLASS -> container[descriptor.getElementName(index)]
        descriptor.kind == StructureKind.MAP && index % 2 == 1 -> container.fields.nodes.getOrNull(index / 2)
        else -> null
    } ?: composite.decodeSerializableElement(descriptor, index, JsonElement.serializer())
}
