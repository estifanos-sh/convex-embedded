import type { ModuleMap } from "../runtime/runner";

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
