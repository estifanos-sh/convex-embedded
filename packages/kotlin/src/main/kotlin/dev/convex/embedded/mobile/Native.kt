package dev.convex.embedded.mobile

import java.nio.ByteBuffer

/** Where the core's thread answers a posted call: once, on that thread, with the reply in a direct buffer. */
fun interface Settle {
  fun settle(reply: ByteBuffer)
}

/**
 * The library's C ABI through JNI (`crates/mobile/src/jni.rs`): one handle per store, whose core
 * runs on a thread of its own. Every call but `frame`, `transferChunk` and `transferAppend`
 * returns at once; those three wait on the core's thread and are called from threads that serve
 * nothing else.
 */
object Native {
  init {
    System.loadLibrary("convex_embedded_mobile")
  }

  external fun bridgeContractId(): String

  external fun wireContractId(): String

  external fun storageBindingContractId(): String

  external fun open(path: String, selectorKey: String, defaultIdentityKey: String): Long

  external fun delete(path: String)

  /** Posts the first `length` bytes of the direct buffer `request` and answers through `settle`. */
  external fun post(handle: Long, request: ByteBuffer, length: Int, settle: Settle)

  /** Hands the replication driver one frame of `socket`, waiting until it took it; whether it still reads. */
  external fun frame(handle: Long, socket: Long, message: String): Boolean

  /** The `index`th chunk the POST `op` sends, in a direct buffer ready to read, or null past the last. */
  external fun transferChunk(handle: Long, op: Int, index: Int, reuse: ByteBuffer?): ByteBuffer?

  external fun transferAppend(handle: Long, op: Int, piece: ByteBuffer, length: Int)

  external fun close(handle: Long)
}
