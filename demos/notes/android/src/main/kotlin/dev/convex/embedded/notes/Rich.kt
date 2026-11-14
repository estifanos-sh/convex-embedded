package dev.convex.embedded.notes

import kotlinx.serialization.json.JsonElement

/** A block's rich text as the editor writes it: marks count Unicode scalars, as the engine's do. */
data class Content(val text: String, val marks: List<Mark>) {
    /** The arguments of `blocks:edit`'s `content`. */
    fun wire(): Map<String, Any?> = mapOf(
        "text" to text,
        "marks" to marks.map { mapOf("from" to it.from.toDouble(), "to" to it.to.toDouble(), "key" to it.key, "value" to it.value.plain()) },
    )
}

fun content(rich: BlockRow.Rich): Content = Content(rich.text, marks(rich))

/** The scalar index of the UTF-16 offset [at] in [text], clamped to it; an offset inside a surrogate pair is the scalar it splits. */
fun scalarAt(text: String, at: Int): Int {
    var units = 0
    var index = 0
    var cursor = 0
    while (cursor < text.length) {
        val width = Character.charCount(text.codePointAt(cursor))
        units += width
        if (units > at) return index
        cursor += width
        index++
    }
    return index
}

/** The offset [at] of [base], the text an editor showed, in [current]: past the change between them it moves with it; inside it, it lands at the change's end. */
fun mapped(current: String, base: String?, at: Int): Int {
    if (base == null || base == current) return at
    var prefix = 0
    while (prefix < base.length && prefix < current.length && base[prefix] == current[prefix]) prefix++
    var suffix = 0
    while (suffix + prefix < base.length && suffix + prefix < current.length &&
        base[base.length - suffix - 1] == current[current.length - suffix - 1]
    ) {
        suffix++
    }
    return when {
        at <= prefix -> at
        at >= base.length - suffix -> at + current.length - base.length
        else -> current.length - suffix
    }
}

/** The scalars [from] to [to] of a text, replaced by [inserted] scalars. */
data class Splice(val from: Int, val to: Int, val inserted: Int)

private class Span(val from: Int, val to: Int, var text: List<Int>)

private fun scalars(text: String): List<Int> = text.codePoints().toArray().toList()

private fun text(scalars: List<Int>): String =
    StringBuilder().also { out -> scalars.forEach { out.appendCodePoint(it) } }.toString()

/** How many leading and trailing values [left] and [right] share, never overlapping. */
private fun shared(left: List<Int>, right: List<Int>): Pair<Int, Int> {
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

/**
 * The spans of [current] to replace, in ascending order. With a [base], the edit is what changed
 * from [base] to [next] and the other writer's change is what changed from [base] to [current]:
 * every removed scalar that change did not touch is removed; the inserted text goes before the
 * other's change, or after it when the edit began inside it. With no base, [current] is replaced
 * by [next].
 */
private fun spans(current: List<Int>, base: List<Int>?, next: List<Int>): List<Span> {
    if (base == null) {
        val (prefix, suffix) = shared(current, next)
        return listOf(Span(prefix, current.size - suffix, next.subList(prefix, next.size - suffix)))
    }
    val (start, changedSuffix) = shared(base, next)
    val end = base.size - changedSuffix
    val text = next.subList(start, next.size - changedSuffix)
    val (keptPrefix, keptSuffix) = shared(base, current)
    val tail = base.size - keptSuffix
    val shift = current.size - base.size
    val before = Span(start, maxOf(start, minOf(end, keptPrefix)), emptyList())
    val after = Span(minOf(end, maxOf(start, tail)) + shift, end + shift, emptyList())
    val inside = start > keptPrefix && start < tail
    val at = if (inside) current.size - keptSuffix else if (start <= keptPrefix) start else start + shift
    val found = listOf(before, after).filter { it.to > it.from }.toMutableList()
    if (text.isEmpty()) return found
    val merge = found.firstOrNull { it.from == at }
    if (merge != null) {
        merge.text = text
    } else {
        found.add(Span(at, at, text))
        found.sortBy { it.from }
    }
    return found
}

/** [current] with the edit from [base] to [next] laid where [base] still agrees with it, and where the edit landed. */
fun placed(current: String, base: String?, next: String): Pair<String, List<Splice>> {
    val all = scalars(current)
    val found = spans(all, base?.let(::scalars), scalars(next))
    val out = ArrayList<Int>()
    var at = 0
    for (span in found) {
        out.addAll(all.subList(at, span.from))
        out.addAll(span.text)
        at = span.to
    }
    out.addAll(all.subList(at, all.size))
    return text(out) to found.map { Splice(it.from, it.to, it.text.size) }
}

/** The title [current] becomes once the edit from [base] to [next] lands on it; with no base, [next]. */
fun rebase(current: String, base: String?, next: String): String = placed(current, base, next).first

/**
 * The marks after the scalars [from] to [to] became [inserted] scalars: a mark before the window
 * stays, one after it moves with the text, and one the edit lands strictly inside grows over what
 * was typed there; typing at a mark's edge leaves the typed scalars unmarked.
 */
fun shifted(marks: List<Mark>, from: Int, to: Int, inserted: Int): List<Mark> {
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

/** The content after an editor's input changed from [base], the text it showed, to [next]: the change laid onto [current] where [base] still stands, its marks following the text. */
fun typed(current: Content, base: String?, next: String): Content {
    val (text, splices) = placed(current.text, base, next)
    var marks = current.marks
    for (splice in splices.asReversed()) marks = shifted(marks, splice.from, splice.to, splice.inserted)
    return Content(text, marks)
}

/** [marks] with [key] set to [value] over the scalars [from] to [to], or cleared there on null. */
fun marked(marks: List<Mark>, from: Int, to: Int, key: String, value: JsonElement?): List<Mark> {
    val kept = marks.flatMap { mark ->
        if (mark.key != key || mark.to <= from || mark.from >= to) {
            listOf(mark)
        } else {
            listOfNotNull(
                if (mark.from < from) mark.copy(to = from) else null,
                if (mark.to > to) mark.copy(from = to) else null,
            )
        }
    }
    return if (value == null || from >= to) kept else kept + Mark(from, to, key, value)
}
