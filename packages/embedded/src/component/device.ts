// docs/spec/runtime/bundler.yaml, Bundled

const base = { placement: "replicated", visibility: "internal" } as const;

export const query = <Definition extends object>(definition: Definition) => ({
  kind: "query" as const,
  ...base,
  ...definition,
});

export const mutation = <Definition extends object>(definition: Definition) => ({
  kind: "mutation" as const,
  ...base,
  ...definition,
});
