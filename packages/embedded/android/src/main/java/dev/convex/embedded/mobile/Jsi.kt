package dev.convex.embedded.mobile

object Jsi {
  init {
    System.loadLibrary("convex_embedded_jsi")
  }

  external fun install(runtime: Long, name: String)
}
