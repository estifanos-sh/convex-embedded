#ifndef CONVEX_EMBEDDED_CALLS_H
#define CONVEX_EMBEDDED_CALLS_H

#ifdef __cplusplus
extern "C" {
#endif

/// Sets `call` on the object the JSI value `target` points to holds, in the JSI
/// runtime `runtime` points to: the host function that posts the core's thread one encoded call
/// (`src/expo/store.ts`, `ExpoLoop`).
void ConvexEmbeddedCallsInstall(void *runtime, const void *target);

#ifdef __cplusplus
}
#endif

#endif
