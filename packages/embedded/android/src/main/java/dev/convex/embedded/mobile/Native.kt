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
  external fun call(handle: Long, request: ByteBuffer): ByteBuffer
  external fun frame(handle: Long, socket: Int, message: String): Boolean
  external fun clockRead(handle: Long): Double
  external fun exportFile(handle: Long, key: String, path: String): Boolean
  external fun fileChunk(handle: Long, content: Long, index: Int, reuse: ByteBuffer?): ByteBuffer?
  external fun fileAppend(handle: Long, stage: Long, piece: ByteBuffer, length: Int)
  external fun fileImport(handle: Long, stage: Long, data: ByteArray, offset: Int, size: Int, chunk: Int)
  external fun fileBody(handle: Long, key: String): LongArray?
  external fun fileFill(handle: Long, content: Long, size: Long, target: ByteArray): Boolean
  external fun close(handle: Long)
}
