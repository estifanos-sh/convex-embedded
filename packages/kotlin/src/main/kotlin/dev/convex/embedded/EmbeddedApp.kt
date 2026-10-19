package dev.convex.embedded

import dev.convex.embedded.wire.DataFile
import dev.convex.embedded.wire.Reader
import dev.convex.embedded.wire.Schema
import dev.convex.embedded.wire.readSchema

/**
 * The application a build produced: its functions as QuickJS bytecode (the pack the core runs every
 * handler from), its schema as the core's binding encodes it, the hash of its module graph, and
 * where the ICU data is, which the core maps in place.
 */
class EmbeddedApp(
  val pack: ByteArray,
  val schema: Schema,
  val moduleGraphHash: String,
  val data: DataFile,
) {
  companion object {
    /** The application from its build's three files: the pack, the encoded schema and the hash. */
    fun decode(pack: ByteArray, schema: ByteArray, moduleGraphHash: String, data: DataFile): EmbeddedApp {
      val input = Reader(schema)
      val read = readSchema(input)
      input.finish()
      return EmbeddedApp(pack, read, moduleGraphHash, data)
    }
  }
}
