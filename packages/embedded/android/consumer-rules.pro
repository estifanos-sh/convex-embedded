# The module's C++ (`src/main/cpp`) and the core's JNI entry points (`crates/mobile/src/jni.rs`)
# reach these by name.
-keep class dev.convex.embedded.rn.ConvexEmbeddedPlatform { public *; }
-keep class dev.convex.embedded.rn.Native { *; }
-keep class dev.convex.embedded.mobile.Native { *; }
