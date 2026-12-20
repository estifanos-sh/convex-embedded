package sh.estifanos.convex.embedded

/// docs/spec/runtime/kotlin.yaml, Opened; docs/spec/runtime/calls.yaml, Install
internal class EmbeddedApp(
  val root: String,
  val schemaHash: String,
  val moduleGraphHash: String,
  val schema: ByteArray,
)
