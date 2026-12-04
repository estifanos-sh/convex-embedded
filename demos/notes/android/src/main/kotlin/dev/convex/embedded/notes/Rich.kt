package dev.convex.embedded.notes


/** A block's rich text as the editor writes it: marks count Unicode scalars, as the engine's do. */
data class Content(val text: String, val marks: List<Mark>) {
    /** The arguments of `blocks:edit`'s `content`. */
    fun wire(): Map<String, Any?> = mapOf(
        "text" to text,
        "marks" to marks.map { mapOf("from" to it.from.toDouble(), "to" to it.to.toDouble(), "key" to it.key, "value" to it.value.plain()) },
    )
}
