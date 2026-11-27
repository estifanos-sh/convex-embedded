import type { SerializedAnalysis } from "../schema/analysis";
import type { EmbeddedSchema, ReachedDataModel, ReplicatedDataModel } from "../schema/define";
import type { EmbeddedComponent } from "./define";
import { Deployment } from "./deployment";
import { Installation } from "./installation";
import { Serialized } from "./serialized";
import type { Placements } from "./query";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "./replicated";
import { Surface } from "./surface";

/** @public The type of the generated settle transport's `settled.folds`, which its declarations name. */
export type { Folds } from "./folds";
export { Settle } from "./settle";
export { Runs } from "./runs";
export { Transport } from "./transport";

const PLACED = {
  query: { kind: "query", placement: "replicated", visibility: "public" },
  mutation: { kind: "mutation", placement: "replicated", visibility: "public" },
  "internal query": { kind: "query", placement: "replicated", visibility: "internal" },
  "internal mutation": { kind: "mutation", placement: "replicated", visibility: "internal" },
  "remote query": { kind: "query", placement: "remote", visibility: "public" },
  "remote mutation": { kind: "mutation", placement: "remote", visibility: "public" },
  "remote action": { kind: "action", placement: "remote", visibility: "public" },
} as const;

/**
 * How a module's builders name a function they can reach: a replicated query or mutation by its
 * kind, `internal` before it for an internal one, any other by `remote` and its kind.
 */
export type Placed = keyof typeof PLACED;

/**
 * A replicated function's context over `Schema`'s replicated tables, and a mutation's over the
 * deployment's own too, as the generated `_embedded/<module>.ts` exports it. Written over the
 * schema, so a data model that is not assignable to Convex's `GenericDataModel` where a table's
 * type recurses (`e.tree`) still names it.
 */
export type QueryCtxOf<Schema extends EmbeddedSchema> = EmbeddedQueryCtx<
  ReplicatedDataModel<Schema>
>;
export type MutationCtxOf<Schema extends EmbeddedSchema> = EmbeddedMutationCtx<
  ReachedDataModel<Schema>
>;

/**
 * What a module's generated builders pass: the component `defineEmbedded` takes, its schema's
 * analysis as `_embedded/schema.ts` exports it, and the functions the module's handlers can
 * reach, by module and name.
 */
export type ModuleOptions = {
  component: EmbeddedComponent;
  analysis: SerializedAnalysis;
  manifest?: Readonly<Record<string, Readonly<Record<string, Placed>>>>;
};

/**
 * One application module's replicated builders and revision helpers, as its generated
 * `_embedded/<module>.ts` builds them: over a manifest of that module's own functions and of
 * every function its handlers can reach, and without the endpoints, which `convex/embedded.ts`
 * alone builds with the whole manifest. A change to another module's functions leaves this
 * module's bundle as it was.
 *
 * @typeParam Schema The schema supplied to `defineEmbedded`.
 */
export class Module<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor({ component, analysis, manifest }: ModuleOptions) {
    const placements: Placements | undefined =
      manifest === undefined
        ? undefined
        : Object.fromEntries(
            Object.entries(manifest).map(([module, functions]) => [
              module,
              Object.fromEntries(
                Object.entries(functions).map(([name, placed]) => [name, PLACED[placed]]),
              ),
            ]),
          );
    super(
      new Installation({ component, manifest: placements, schema: new Serialized(analysis) }),
      new Deployment(),
    );
  }
}
