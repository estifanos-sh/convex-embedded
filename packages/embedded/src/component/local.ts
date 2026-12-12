import { revisionFunctions as functions } from "./definitions";

// docs/spec/runtime/modules.yaml, References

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
