package dev.convex.embedded.notes

import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull

/**
 * A block's rich text as the editor writes it: marks count Unicode scalars, as the engine's do. Its
 * text math is `demos/notes/lib/rich.ts`'s and `demos/notes/lib/title.ts`'s, which a shared block's
 * handlers run; a private block's runs here, on the plaintext only a member's device opens
 * (docs/spec/fields/sealed.yaml, Blind).
 */
data class Content(val text: String, val marks: List<Mark>) {
    /** The arguments of `blocks:edit`'s `content`. */
    fun wire(): Map<String, Any?> = mapOf(
        "text" to text,
        "marks" to marks.map { mapOf("from" to it.from.toDouble(), "to" to it.to.toDouble(), "key" to it.key, "value" to it.value.plain()) },
    )

    /** The text after the field changed from [base], the text it showed, to [next], its marks following it. */
    fun typed(base: String?, next: String): Content {
        val (landed, splices) = placed(text, base, next)
        var moved = marks
        for (splice in splices.asReversed()) moved = shifted(moved, splice.from, splice.to, splice.inserted)
        return Content(landed, moved)
    }

    /** [key] set to [value] over the UTF-16 offsets [from] to [to] of [base], or cleared there on null. */
    fun marked(base: String, from: Int, to: Int, key: String, value: JsonElement?): Content {
        val start = scalarAt(text, mapped(text, base, from))
        val end = scalarAt(text, mapped(text, base, to))
        val kept = marks.flatMap { mark ->
            if (mark.key != key || mark.to <= start || mark.from >= end) {
                listOf(mark)
            } else {
                listOfNotNull(
                    if (mark.from < start) mark.copy(to = start) else null,
                    if (mark.to > end) mark.copy(from = end) else null,
                )
            }
        }
        val set = value?.takeIf { it != JsonNull && start < end }
        return Content(text, if (set == null) kept else kept + Mark(start, end, key, set))
    }

    /** Enter at the UTF-16 offset [at] of [base]: the text before it and the text after it, each with its marks. */
    fun cut(at: Int, base: String?): Pair<Content, Content> {
        val point = scalarAt(text, mapped(text, base, at))
        val all = scalars(text)
        return Content(all.subList(0, point).joinToString(""), clipped(marks, 0, point)) to
            Content(all.subList(point, all.size).joinToString(""), clipped(marks, point, all.size))
    }

    /** Backspace at [other]'s start: its text and marks after these. */
    fun joined(other: Content): Content {
        val offset = scalars(text).size
        return Content(text + other.text, marks + other.marks.map { it.copy(from = it.from + offset, to = it.to + offset) })
    }

    /** A markdown shortcut's text: [strip], the prefix typed to ask for it, leaves its start. */
    fun stripped(strip: String): Content =
        if (strip.isEmpty() || !text.startsWith(strip)) this else typed(text, text.substring(strip.length))
}

/** A private block's type and opened value: what `blocks:sealedWrite` seals whole. */
data class Plain(val type: String, val content: Content, val props: Map<String, Any?>) {
    fun sealed(): Map<String, Any?> = mapOf("content" to content.wire(), "props" to props)
}

private fun scalars(text: String): List<String> {
    val all = ArrayList<String>()
    var at = 0
    while (at < text.length) {
        val next = text.offsetByCodePoints(at, 1)
        all.add(text.substring(at, next))
        at = next
    }
    return all
}

/** The scalar index of the UTF-16 offset [at] in [text], clamped to it; an offset inside a surrogate pair is the scalar it splits. */
private fun scalarAt(text: String, at: Int): Int {
    var units = 0
    var index = 0
    for (scalar in scalars(text)) {
        units += scalar.length
        if (units > at) return index
        index++
    }
    return index
}

/** The UTF-16 offset [at] of [base] in [current]: past the change between them it moves with it; inside it, it lands at its end. */
private fun mapped(current: String, base: String?, at: Int): Int {
    if (base == null || base == current) return at
    var prefix = 0
    while (prefix < base.length && prefix < current.length && base[prefix] == current[prefix]) prefix++
    var suffix = 0
    while (suffix + prefix < base.length && suffix + prefix < current.length &&
        base[base.length - suffix - 1] == current[current.length - suffix - 1]
    ) {
        suffix++
    }
    if (at <= prefix) return at
    if (at >= base.length - suffix) return at + current.length - base.length
    return current.length - suffix
}

private fun shifted(marks: List<Mark>, from: Int, to: Int, inserted: Int): List<Mark> {
    val shift = inserted - (to - from)
    return marks.flatMap { mark ->
        when {
            mark.to <= from -> listOf(mark)
            mark.from >= to -> listOf(mark.copy(from = mark.from + shift, to = mark.to + shift))
            else -> {
                val end = maxOf(from + inserted, mark.to + shift)
                if (end > mark.from) listOf(mark.copy(to = end)) else emptyList()
            }
        }
    }
}

private fun clipped(marks: List<Mark>, from: Int, to: Int): List<Mark> =
    marks.mapNotNull { mark ->
        val start = maxOf(mark.from, from)
        val end = minOf(mark.to, to)
        if (end > start) mark.copy(from = start - from, to = end - from) else null
    }

private class Splice(val from: Int, val to: Int, val inserted: Int)

private class Span(val from: Int, val to: Int, var text: String)

/** `title.ts`'s `placed`: the text [current] becomes once the edit from [base] to [next] lands on it, and where it landed. */
private fun placed(current: String, base: String?, next: String): Pair<String, List<Splice>> {
    val all = scalars(current)
    val spans = spans(all, base?.let(::scalars), scalars(next))
    val text = StringBuilder()
    var at = 0
    for (span in spans) {
        text.append(all.subList(at, span.from).joinToString("")).append(span.text)
        at = span.to
    }
    text.append(all.subList(at, all.size).joinToString(""))
    return text.toString() to spans.map { Splice(it.from, it.to, scalars(it.text).size) }
}

private fun shared(left: List<String>, right: List<String>): Pair<Int, Int> {
    var prefix = 0
    while (prefix < left.size && prefix < right.size && left[prefix] == right[prefix]) prefix++
    var suffix = 0
    while (suffix + prefix < left.size && suffix + prefix < right.size &&
        left[left.size - suffix - 1] == right[right.size - suffix - 1]
    ) {
        suffix++
    }
    return prefix to suffix
}

private fun spans(current: List<String>, base: List<String>?, next: List<String>): List<Span> {
    if (base == null) {
        val (prefix, suffix) = shared(current, next)
        return listOf(Span(prefix, current.size - suffix, next.subList(prefix, next.size - suffix).joinToString("")))
    }
    val (changedPrefix, changedSuffix) = shared(base, next)
    val start = changedPrefix
    val end = base.size - changedSuffix
    val text = next.subList(start, next.size - changedSuffix).joinToString("")
    val (keptPrefix, keptSuffix) = shared(base, current)
    val tail = base.size - keptSuffix
    val shift = current.size - base.size
    val before = Span(start, maxOf(start, minOf(end, keptPrefix)), "")
    val after = Span(minOf(end, maxOf(start, tail)) + shift, end + shift, "")
    val inside = start > keptPrefix && start < tail
    val at = if (inside) current.size - keptSuffix else if (start <= keptPrefix) start else start + shift
    val spans = listOf(before, after).filter { it.to > it.from }.toMutableList()
    if (text.isEmpty()) return spans
    val merge = spans.firstOrNull { it.from == at }
    if (merge != null) {
        merge.text = text
    } else {
        spans.add(Span(at, at, text))
        spans.sortBy { it.from }
    }
    return spans
}
