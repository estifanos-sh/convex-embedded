package dev.convex.embedded.mobile

object Rows {
  init {
    System.loadLibrary("convex_embedded_rows")
  }

  external fun install(runtime: Long, name: String)
}
