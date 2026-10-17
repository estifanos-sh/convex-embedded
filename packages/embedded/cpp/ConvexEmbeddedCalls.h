#ifndef CONVEX_EMBEDDED_CALLS_H
#define CONVEX_EMBEDDED_CALLS_H

#ifdef __cplusplus
extern "C" {
#endif

/// Sets `call` and `callSync` on the object the JSI value `target` points to holds, in the JSI
/// runtime `runtime` points to: the host functions that hand the store one encoded call
/// (`src/expo/store.ts`, `ExpoTransport`).
void ConvexEmbeddedCallsInstall(void *runtime, const void *target);

#ifdef __cplusplus
}
#endif

#endif
