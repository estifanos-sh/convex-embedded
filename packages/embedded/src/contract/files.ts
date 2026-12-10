import type { Files } from "../../../../docs/spec/storage/outbox.md";
/**
 * The files a store keeps beside its path, on every host: the one declaration of them.
 * `tools/generate.ts` evaluates this module, folds it into the storage contract ID, and generates
 * `STORE_FILES` (`src/lib/files.ts`) and `storage::files::Files` (`crates/storage/src/files.rs`)
 * from it, so the browser worker that opens them and the core that names them hold no copy of
 * their own ({@link Files}).
 */
export const FILES_DECLARATION = {
  /**
   * The engine's pool: the path itself and `pool - 1` files `path-1`, `path-2`, … beside it,
   * made once and reused. It holds the manifest, both logs, a fold's segment, and four segments
   * and merge outputs per level, so the engine's file bound covers a store of ten levels (3^9
   * folds of 8 MiB) before the pool caps it; the browser worker opens a sync access handle for
   * each, well under the about 250 WebKit grants.
   */
  pool: 48,
  /**
   * The outbox's four files, each `path-<suffix>`, outside the pool so nothing the engine writes
   * reaches them: the two files of calls, then the two kept files ({@link Files}). Frozen.
   */
  outbox: ["outbox-0", "outbox-1", "outbox-kept-0", "outbox-kept-1"],
} as const;
