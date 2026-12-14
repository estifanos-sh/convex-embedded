package dev.convex.embedded.notes

/** A shipped build logs no latencies (the bench build's `Perf` does). */
object Perf {
    @Suppress("UNUSED_PARAMETER")
    fun bytes(name: String, args: Map<String, Any?>) = Unit

    @Suppress("UNUSED_PARAMETER")
    fun watch(name: String, since: Long) = Unit
}
