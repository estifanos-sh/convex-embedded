import { revisionFunctions as functions } from "./definitions";

// The embedded component's `rev` module as plain definitions: a device runs it in its own engine
// without `convex/server`, as the pack's module `_component/embedded/rev`, and the store holds
// its tables under their prefix. The deployment registers the same functions with Convex's
// builders (`rev.ts`).

const base = { placement: "replicated", visibility: "internal" } as const;

export const create = {
  kind: "mutation",
  ...base,
  ...functions.create,
};

export const retain = {
  kind: "mutation",
  ...base,
  ...functions.retain,
};

export const restore = {
  kind: "mutation",
  ...base,
  ...functions.restore,
};

export const remove = {
  kind: "mutation",
  ...base,
  ...functions.remove,
};

export const get = { kind: "query", ...base, ...functions.get };

export const list = { kind: "query", ...base, ...functions.list };
