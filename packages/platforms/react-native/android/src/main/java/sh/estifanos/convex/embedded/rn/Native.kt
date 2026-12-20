package sh.estifanos.convex.embedded.rn

import android.content.res.AssetManager

/// docs/spec/runtime/host.yaml, Attached, Chunked; docs/spec/runtime/native.yaml, Pooled
object Native {
  init {
    System.loadLibrary("convex_embedded_host")
  }

  /// docs/spec/runtime/host.yaml, Attached; docs/spec/runtime/native.yaml, Packaged
  external fun attach(platform: ConvexEmbeddedPlatform, assets: AssetManager)

  /// docs/spec/runtime/native.yaml, Answered, Once
  external fun settle(token: Long, ok: Boolean, text: String?, number: Double)

  /// docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/host.yaml, Wiped
  external fun slotted(token: Long, error: String?, secret: ByteArray?)

  /// docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/calls.yaml, Coded
  external fun failure(code: String, message: String): String?

  external fun exportFile(handle: Long, op: Int, size: Long, path: String): Boolean

  external fun fileImport(handle: Long, op: Int, data: ByteArray, offset: Int, size: Int, chunk: Int)

  external fun fileFill(handle: Long, op: Int, size: Long, target: ByteArray): Boolean
}
