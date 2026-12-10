package dev.convex.embedded.rn

import android.content.res.AssetManager

/**
 * The library's JNI surface only React Native's platform calls (`crates/host/src/abi/jni/mod.rs`),
 * beside the Android library's own (`dev.convex.embedded.host.Native`): attaching the platform the
 * C++ module reaches, ending its operations, and the files and blobs it moves. Each call that waits
 * on the store's thread comes from a thread that serves nothing else.
 */
object Native {
  init {
    System.loadLibrary("convex_embedded_host")
  }

  /** Hands the library the platform the C++ module reaches through it, and the application's assets. */
  external fun attach(platform: ConvexEmbeddedPlatform, assets: AssetManager)

  /** Ends the operation `token` names: `ok` with `text` and `number`, or its failure in `text`. */
  external fun settle(token: Long, ok: Boolean, text: String?, number: Double)

  /** Ends the key read `token` names: the key, or its failure in `error`. */
  external fun slotted(token: Long, error: String?, secret: ByteArray?)

  external fun exportFile(handle: Long, op: Int, size: Long, path: String): Boolean

  external fun fileImport(handle: Long, op: Int, data: ByteArray, offset: Int, size: Int, chunk: Int)

  external fun fileFill(handle: Long, op: Int, size: Long, target: ByteArray): Boolean
}
