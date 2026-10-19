package dev.convex.embedded

/**
 * The application a build produced, placed on the device: its manifest's path (the root the core
 * runs every handler from), the hashes of its schema and module graph the manifest records, and
 * its store's schema as the core's binding encodes it.
 */
internal class EmbeddedApp(
  val root: String,
  val schemaHash: String,
  val moduleGraphHash: String,
  val schema: ByteArray,
)
