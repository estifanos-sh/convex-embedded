package dev.convex.embedded.rn

/**
 * The C++ the application's `libappmodules.so` links (`android/src/main/cpp`): the module's
 * platform hook and the answers this platform ends its operations with. Text crosses as UTF-8
 * `ByteArray`s, which JNI's modified UTF-8 strings would not carry for every character.
 */
object Native {
  @JvmStatic external fun attach(platform: ConvexEmbeddedPlatform)

  /** Ends the operation `token` names: `ok` with `text` and `number`, or its failure in `text`. */
  @JvmStatic external fun settle(token: Long, ok: Boolean, text: ByteArray?, number: Double)

  /** Ends the fetch `token` names: its response, or its failure in `error`. */
  @JvmStatic
  external fun fetched(
    token: Long,
    error: ByteArray?,
    status: Int,
    statusText: ByteArray,
    names: Array<ByteArray>,
    values: Array<ByteArray>,
    body: ByteArray,
    url: ByteArray,
  )
}
