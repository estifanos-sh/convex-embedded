#ifndef CONVEX_EMBEDDED_ROWS_H
#define CONVEX_EMBEDDED_ROWS_H

#ifdef __cplusplus
extern "C" {
#endif

/// Sets `docs` on the object the JSI value `target` points to holds, in the JSI runtime `runtime`
/// points to: the host function `docs(names, rows, commitTs)` that walks a page's rows
/// (`Rows.built`).
void ConvexEmbeddedRowsInstall(void *runtime, const void *target);

#ifdef __cplusplus
}
#endif

#endif
