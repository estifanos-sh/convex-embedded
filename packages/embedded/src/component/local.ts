import type { ModuleMap } from "../runtime/runner";

// Loaded on first call rather than at module scope. `protocol` statically imports the three CRDT
// verifier artifacts, so an eager entry pulls 2.7 MB of Wasm into every client's initial graph and,
// in a browser worker, blocks its bundle evaluation on three top-level-await fetches. The Convex
// runtime is unaffected: it loads each component module as its own entry, not through this map.
export const embeddedComponentModules: ModuleMap = {
  crdt: async () => {
    const { get, list, remove } = await import("./crdt");
    return { get, list, remove };
  },
  file: async () => {
    const { read, remove } = await import("./file");
    return { read, remove };
  },
  mutation: async () => {
    const { delete: mutationDelete, read } = await import("./mutation");
    return { delete: mutationDelete, read };
  },
  rev: async () => {
    const {
      checkpointWrite,
      create,
      createLocal,
      createReplay,
      get,
      list,
      remove,
      restoreRead,
      retain,
      retainLocal,
      restore,
    } = await import("./rev");
    return {
      checkpointWrite,
      create,
      createLocal,
      createReplay,
      get,
      list,
      remove,
      restoreRead,
      retain,
      retainLocal,
      restore,
    };
  },
};
