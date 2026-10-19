package dev.convex.embedded.rn

import java.nio.ByteBuffer

/**
 * The C++ the application's `libappmodules.so` links (`android/src/main/cpp`): the module's
 * platform hook and the library's store calls this platform makes from its threads. Text crosses as
 * UTF-8 `ByteArray`s, which JNI's modified UTF-8 strings would not carry for every character.
 */
object Native {
  @JvmStatic external fun attach(platform: ConvexEmbeddedPlatform)

  /** Ends the operation `token` names: `ok` with `text` and `number`, or its failure in `text`. */
  @JvmStatic external fun settle(token: Long, ok: Boolean, text: ByteArray?, number: Double)

  @JvmStatic external fun frame(handle: Long, socket: Int, message: ByteArray): Boolean

  /** The device's network went up or down; a store already closed ignores it. */
  @JvmStatic external fun network(handle: Long, online: Boolean)

  @JvmStatic external fun exportFile(handle: Long, op: Int, size: Long, path: ByteArray): Boolean

  @JvmStatic
  external fun transferChunk(handle: Long, op: Int, index: Int, reuse: ByteBuffer?): ByteBuffer?

  @JvmStatic external fun transferAppend(handle: Long, op: Int, piece: ByteBuffer, length: Int)

  @JvmStatic
  external fun fileImport(handle: Long, op: Int, data: ByteArray, offset: Int, size: Int, chunk: Int)

  @JvmStatic external fun fileFill(handle: Long, op: Int, size: Long, target: ByteArray): Boolean
}
