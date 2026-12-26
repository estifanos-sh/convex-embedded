package sh.estifanos.convex.embedded.host

import java.nio.ByteBuffer

/// docs/spec/runtime/kotlin.yaml, Jni
internal fun interface Settle {
  fun settle(reply: ByteBuffer)
}

/// docs/spec/runtime/kotlin.yaml, Jni
internal fun interface Performer {
  fun perform(turn: ByteBuffer)
}

/** docs/spec/queries/watches.yaml, Taken */
internal interface Released {
  fun hand()

  fun shown()
}

/// docs/spec/runtime/kotlin.yaml, Jni
internal fun interface Settled {
  fun settled(handle: Long, error: String?)
}

/// docs/spec/runtime/kotlin.yaml, Jni
internal fun interface Placed {
  fun placed(graph: String?, schema: String?, store: ByteArray?, error: String?)
}

/// docs/spec/runtime/kotlin.yaml, Jni
internal object Native {
  init {
    System.loadLibrary("convex_embedded_host")
  }

  /// docs/spec/runtime/kotlin.yaml, Jni; docs/spec/sync/contracts.yaml, Admit
  external fun admit(bridge: String, wire: String, storage: String)

  /// docs/spec/storage/cipher.md, Key; docs/spec/sync/keys.yaml, Slot
  external fun storeSlot(path: String): String

  /// docs/spec/sync/driver.yaml, Early
  external fun dial(deployment: String, header: String): String?

  /// docs/spec/runtime/kotlin.yaml, Marshalled
  external fun jsonRead(text: String): ByteArray

  /// docs/spec/runtime/kotlin.yaml, Opened
  external fun open(
    path: String,
    selectorKey: String,
    defaultIdentityKey: String,
    key: ByteArray,
    performer: Performer,
    settled: Settled,
  )

  /// docs/spec/runtime/kotlin.yaml, Opened
  external fun map(root: String, placed: Placed)

  /// docs/spec/runtime/kotlin.yaml, Jni
  external fun post(handle: Long, request: ByteBuffer, length: Int, settle: Settle)

  /// docs/spec/runtime/kotlin.yaml, Jni
  external fun give(handle: Long, inputs: ByteBuffer, length: Int): Long

  /// docs/spec/runtime/kotlin.yaml, Lines, Jni
  external fun frame(handle: Long, socket: Long, message: String): String?

  /// docs/spec/runtime/kotlin.yaml, Transferred, Jni
  external fun transferChunk(handle: Long, op: Int, index: Int, reuse: ByteBuffer?): ByteBuffer?

  external fun transferAppend(handle: Long, op: Int, piece: ByteBuffer, length: Int)

  /// docs/spec/runtime/kotlin.yaml, Closed
  external fun close(handle: Long, settled: Settled)

  /** docs/spec/queries/watches.yaml, Taken */
  external fun holdOpen(): Long

  external fun holdClose(hold: Long)

  external fun holdMake(hold: Long, landed: LongArray): Boolean

  /** docs/spec/runtime/kernel.yaml, Acked */
  external fun holdApplied(hold: Long, landed: LongArray): Boolean

  external fun holdHeld(hold: Long, releases: LongArray): Boolean

  external fun holdUnmake(hold: Long): Boolean

  external fun holdLand(
    hold: Long,
    stood: Boolean,
    landed: Long,
    took: Int,
    subscribers: LongArray,
    hands: Array<Released>,
  )

  external fun holdRelease(hold: Long)

  external fun holdClear(hold: Long)
}
