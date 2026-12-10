package dev.convex.embedded.host

import dev.convex.embedded.EmbeddedApp
import dev.convex.embedded.StoreFailure
import java.nio.ByteBuffer
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine

/** Where the core's thread answers a posted call: once, on that thread, with the reply in a direct buffer. */
fun interface Settle {
  fun settle(reply: ByteBuffer)
}

/**
 * What performs a store's effects: each turn's reply, every effect the core released in order (a
 * failed reply once the store failed), on the store's own thread, in a direct buffer the JVM owns.
 */
fun interface Performer {
  fun perform(turn: ByteBuffer)
}

/** docs/spec/queries/watches.yaml, Taken */
interface Released {
  fun hand()

  fun shown()
}

/** Where an open or close answers: once, on a thread the library owns; `error` is null on success. */
fun interface Settled {
  fun settled(handle: Long, error: String?)
}

/**
 * Where a pack's reading answers: once, on a thread the library owns, with the manifest's hashes
 * and the store's encoded schema, or with `error` and nothing else.
 */
fun interface Placed {
  fun placed(graph: String?, schema: String?, store: ByteArray?, error: String?)
}

/**
 * The host library's JNI (`crates/host/src/abi/jni/mod.rs`): one handle per store, whose core runs
 * on a thread of its own. Every call but `frame`, `transferChunk` and `transferAppend`
 * returns at once and answers through its callback, or queues its input; those three wait on the
 * core's thread and are called from threads that serve nothing else.
 */
internal object Native {
  init {
    System.loadLibrary("convex_embedded_host")
  }

  /**
   * Admits the library for this package's generated contracts; one built from another package
   * throws its `EMBEDDED_RUNTIME` failure.
   */
  external fun admit(bridge: String, wire: String, storage: String)

  /**
   * The name of the secret slot the store at `path` keeps its key in, read or filled before `open`
   * (docs/spec/storage/cipher.md, Key).
   */
  external fun storeSlot(path: String): String

  /** docs/spec/sync/driver.yaml, Early: the URL, a NUL, then the header; null for a refusal. */
  external fun dial(deployment: String, header: String): String?

  /** The value encoding of the Convex value the Convex JSON `text` spells. */
  external fun jsonRead(text: String): ByteArray

  /**
   * Opens the store at `path` under `key`, read from its slot and copied before this returns, its
   * effects reaching `performer`; `settled` receives its handle.
   */
  external fun open(
    path: String,
    selectorKey: String,
    defaultIdentityKey: String,
    key: ByteArray,
    performer: Performer,
    settled: Settled,
  )

  /**
   * Reads the application's pack whose manifest is `root`, inside the app's package, where the
   * build stored it; `placed` receives its hashes and schema.
   */
  external fun map(root: String, placed: Placed)

  /** Posts the first `length` bytes of the direct buffer `request` and answers through `settle`. */
  external fun post(handle: Long, request: ByteBuffer, length: Int, settle: Settle)

  /**
   * Queues the inputs the first `length` bytes of the direct buffer `inputs` encode for the core's
   * next turn: the number the store gave the call or watch they open under the number 0, else 0.
   */
  external fun give(handle: Long, inputs: ByteBuffer, length: Int): Long

  /**
   * Hands the replication driver one frame of `socket`, waiting until it took it: null once taken,
   * else the core's reason it reads no more, which the socket is closed with.
   */
  external fun frame(handle: Long, socket: Long, message: String): String?

  /** The `index`th chunk the POST `op` sends, in a direct buffer ready to read, or null past the last. */
  external fun transferChunk(handle: Long, op: Int, index: Int, reuse: ByteBuffer?): ByteBuffer?

  external fun transferAppend(handle: Long, op: Int, piece: ByteBuffer, length: Int)

  /** Closes the store; `settled` is called once it has released its files. */
  external fun close(handle: Long, settled: Settled)

  /** docs/spec/queries/watches.yaml, Taken */
  external fun holdOpen(): Long

  external fun holdClose(hold: Long)

  external fun holdMake(hold: Long, landed: LongArray): Boolean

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

private suspend fun settling(start: (Settled) -> Unit): Long =
  suspendCancellableCoroutine { continuation ->
    try {
      start(
        Settled { handle, error ->
          if (error == null) continuation.resume(handle) else continuation.resumeWithException(StoreFailure.bridge(error))
        },
      )
    } catch (error: IllegalStateException) {
      continuation.resumeWithException(StoreFailure(error.message ?: "the store failed"))
    }
  }

/** The handle of the store opened at `path` under `key`, whose effects reach `performer`. */
internal suspend fun Native.opened(
  path: String,
  selectorKey: String,
  defaultIdentityKey: String,
  key: ByteArray,
  performer: Performer,
): Long = settling { open(path, selectorKey, defaultIdentityKey, key, performer, it) }

/** The application whose manifest is `root`, inside the app's package, which the core installs. */
internal suspend fun Native.mapped(root: String): EmbeddedApp =
  suspendCancellableCoroutine { continuation ->
    try {
      map(root) { graph, schema, store, error ->
        if (error != null || graph == null || schema == null || store == null) {
          continuation.resumeWithException(StoreFailure.bridge(error ?: "the pack was not read"))
        } else {
          continuation.resume(EmbeddedApp(root, schema, graph, store))
        }
      }
    } catch (error: IllegalStateException) {
      continuation.resumeWithException(StoreFailure(error.message ?: "the pack was not read"))
    }
  }

/** Returns once the store at `handle` has released its files. */
internal suspend fun Native.closed(handle: Long) {
  settling { close(handle, it) }
}
