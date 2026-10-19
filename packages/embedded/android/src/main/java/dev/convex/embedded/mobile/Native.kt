package dev.convex.embedded.mobile

import java.nio.ByteBuffer

/**
 * The library's JNI surface (`crates/mobile/src/jni.rs`) this platform calls from its own threads,
 * over the store the module opened under each handle. Each call that waits on the store's thread
 * comes from a thread that serves nothing else.
 */
object Native {
  init {
    System.loadLibrary("convex_embedded_mobile")
  }

  /** Hands the replication driver one frame of `socket`, waiting until it took it; whether it still reads. */
  external fun frame(handle: Long, socket: Long, message: String): Boolean

  /** The device's network went up or down; a store already closed ignores it. */
  external fun network(handle: Long, online: Boolean)

  external fun exportFile(handle: Long, op: Int, size: Long, path: String): Boolean

  external fun transferChunk(handle: Long, op: Int, index: Int, reuse: ByteBuffer?): ByteBuffer?

  external fun transferAppend(handle: Long, op: Int, piece: ByteBuffer, length: Int)

  external fun fileImport(handle: Long, op: Int, data: ByteArray, offset: Int, size: Int, chunk: Int)

  external fun fileFill(handle: Long, op: Int, size: Long, target: ByteArray): Boolean
}
