/** Each package export the bench applications name, and the source file it builds from
 * (`tsdown.config.ts`), so the oracle's build and {@link Bundled} read one build of `src`. */
export const EXPORTS: readonly (readonly [string, string])[] = [
  ["convex.config", "component/convex.config.ts"],
  ["internal/keyrings", "keyrings/keyrings.ts"],
  ["internal/local", "local/generated.ts"],
  ["internal/queried", "server/queries.ts"],
  ["internal/replicated", "server/module.ts"],
  ["internal/settle", "server/settled.ts"],
  ["internal/transport", "server/transported.ts"],
  ["schema", "schema.ts"],
  ["server", "server.ts"],
  ["values", "values.ts"],
];
