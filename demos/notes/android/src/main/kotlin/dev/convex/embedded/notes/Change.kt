package dev.convex.embedded.notes

/**
 * Where `was` and `now` differ: one window, the longest shared prefix and suffix around it. An
 * offset of `was` before the window keeps its place, one after it moves with the change, and one
 * inside it lands at the window's end in `now`. Laying a read into a field maps its caret through
 * it, and a block's marks, read against its row's text, are mapped through it onto the text its
 * field shows.
 */
class Change(private val was: String, private val now: String) {
    val prefix: Int
    val suffix: Int

    init {
        var prefix = 0
        while (prefix < was.length && prefix < now.length && was[prefix] == now[prefix]) prefix++
        var suffix = 0
        while (
            suffix + prefix < was.length &&
            suffix + prefix < now.length &&
            was[was.length - 1 - suffix] == now[now.length - 1 - suffix]
        ) {
            suffix++
        }
        this.prefix = prefix
        this.suffix = suffix
    }

    /** What replaces the window. */
    val inserted: String get() = now.substring(prefix, now.length - suffix)

    /** The window's end in `was`. */
    val end: Int get() = was.length - suffix

    /** Where `at` lands, kept before text inserted at it: a caret, or the end of a mark. */
    fun map(at: Int): Int = when {
        at <= prefix -> at
        at >= end -> at + now.length - was.length
        else -> now.length - suffix
    }

    /**
     * Where `at` lands, moved past text inserted at it: the start of a mark, so a character typed
     * beside a mark is unmarked (`docs/spec/fields/conflicts.yaml, Marks`).
     */
    fun after(at: Int): Int = when {
        at < prefix -> at
        at >= end -> at + now.length - was.length
        else -> now.length - suffix
    }
}
