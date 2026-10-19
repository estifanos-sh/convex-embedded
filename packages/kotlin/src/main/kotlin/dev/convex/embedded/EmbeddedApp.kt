package dev.convex.embedded

import dev.convex.embedded.wire.Reader
import dev.convex.embedded.wire.Schema
import dev.convex.embedded.wire.readSchema

/**
 * The application a build produced: where its installed pack's manifest is (the pack the core runs
 * every handler from, beside the sections it names), its schema as the core's binding encodes it,
 * and the hash of its module graph.
 */
class EmbeddedApp(
  val root: String,
  val schema: Schema,
  val moduleGraphHash: String,
) {
  companion object {
    /** The application from its installed pack's manifest, its encoded schema and its hash. */
    fun decode(root: String, schema: ByteArray, moduleGraphHash: String): EmbeddedApp {
      val input = Reader(schema)
      val read = readSchema(input)
      input.finish()
      return EmbeddedApp(root, read, moduleGraphHash)
    }
  }
}
