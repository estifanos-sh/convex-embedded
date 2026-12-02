package dev.convex.embedded.host

import android.content.res.AssetManager
import dev.convex.embedded.rn.ConvexEmbeddedPlatform
import java.nio.ByteBuffer

/**
 * The library's JNI surface (`crates/host/src/abi/jni/mod.rs`) this platform calls from its own threads,
 * over the store the module opened under each handle. Each call that waits on the store's thread
 * comes from a thread that serves nothing else.
 */
object Native {
  init {
    System.loadLibrary("convex_embedded_host")
  }

  /** Hands the library the platform the C++ module reaches through it, and the application's assets. */
  external fun attach(platform: ConvexEmbeddedPlatform, assets: AssetManager)

  /** Ends the operation `token` names: `ok` with `text` and `number`, or its failure in `text`. */
  external fun settle(token: Long, ok: Boolean, text: String?, number: Double)

  /** Ends the slot read `token` names: what the slot holds, null when empty, or its failure in `error`. */
  external fun slotted(token: Long, error: String?, secret: ByteArray?)

  /** Ends the fetch `token` names: its response, or its failure in `error`. */
  external fun fetched(
    token: Long,
    error: String?,
    status: Int,
    statusText: String,
    names: Array<String>,
    values: Array<String>,
    body: ByteArray,
    url: String,
  )

  /**
   * Hands the replication driver one frame of `socket`, waiting until it took it on its credit:
   * null once taken, else the core's reason it reads no more.
   */
  external fun frame(handle: Long, socket: Long, message: String): String?

  /** The device's network went up or down; a store already closed ignores it. */
  external fun network(handle: Long, online: Boolean)

  /** The addresses `key` answers at now, as the library's book carries them; a closed store ignores it. */
  external fun found(handle: Long, key: ByteArray, addresses: ByteArray)

  /** The local network's browse started again; a closed store ignores it. */
  external fun browsed(handle: Long)

  external fun exportFile(handle: Long, op: Int, size: Long, path: String): Boolean

  external fun transferChunk(handle: Long, op: Int, index: Int, reuse: ByteBuffer?): ByteBuffer?

  external fun transferAppend(handle: Long, op: Int, piece: ByteBuffer, length: Int)

  external fun fileImport(handle: Long, op: Int, data: ByteArray, offset: Int, size: Int, chunk: Int)

  external fun fileFill(handle: Long, op: Int, size: Long, target: ByteArray): Boolean
}
