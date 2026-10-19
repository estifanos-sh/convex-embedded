package dev.convex.embedded.mobile

import java.nio.ByteBuffer

object Native {
  init {
    System.loadLibrary("convex_embedded_mobile")
  }

  external fun bridgeContractId(): String
  external fun wireContractId(): String
  external fun storageBindingContractId(): String
  external fun open(path: String, selectorKey: String, defaultIdentityKey: String): Long
  external fun delete(path: String)
  external fun frame(handle: Long, socket: Long, message: String): Boolean
  external fun clockRead(handle: Long): Double
  external fun exportFile(handle: Long, op: Int, size: Long, path: String): Boolean
  external fun transferChunk(handle: Long, op: Int, index: Int, reuse: ByteBuffer?): ByteBuffer?
  external fun transferAppend(handle: Long, op: Int, piece: ByteBuffer, length: Int)
  external fun fileImport(handle: Long, op: Int, data: ByteArray, offset: Int, size: Int, chunk: Int)
  external fun fileFill(handle: Long, op: Int, size: Long, target: ByteArray): Boolean
  external fun close(handle: Long)
}
