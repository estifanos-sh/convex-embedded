package dev.convex.embedded.bench

/**
 * The library's `crates/host/src/tally.rs` counts, which a diagnostics build of
 * `libconvex_embedded_host.so` answers: calls, inputs, turns, bytes in, bytes out, the cores' CPU
 * ns, the process's CPU ns and the calling thread's CPU ns.
 */
object Tally {
    init {
        System.loadLibrary("convex_embedded_host")
    }

    @JvmStatic
    external fun read(): LongArray
}
