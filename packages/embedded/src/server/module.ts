import type { SerializedAnalysis } from "../schema/analysis";
import type { EmbeddedSchema, ReachedDataModel, ReplicatedDataModel } from "../schema/define";
import type { EmbeddedComponent } from "./define";
import { Deployment } from "./deployment";
import { Installation } from "./installation";
import { Serialized } from "./serialized";
import type { Placements } from "./query";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "./replicated";
import { Surface } from "./surface";

const PLACED = {
  query: { kind: "query", placement: "replicated", visibility: "public" },
  mutation: { kind: "mutation", placement: "replicated", visibility: "public" },
  "internal query": { kind: "query", placement: "replicated", visibility: "internal" },
  "internal mutation": { kind: "mutation", placement: "replicated", visibility: "internal" },
  "remote query": { kind: "query", placement: "remote", visibility: "public" },
  "remote mutation": { kind: "mutation", placement: "remote", visibility: "public" },
  "remote action": { kind: "action", placement: "remote", visibility: "public" },
} as const;

export type Placed = keyof typeof PLACED;

export type QueryCtxOf<Schema extends EmbeddedSchema> = EmbeddedQueryCtx<
  ReplicatedDataModel<Schema>
>;
export type MutationCtxOf<Schema extends EmbeddedSchema> = EmbeddedMutationCtx<
  ReachedDataModel<Schema>
>;

export type ModuleOptions = {
  component: EmbeddedComponent;
  analysis: SerializedAnalysis;
  manifest?: Readonly<Record<string, Readonly<Record<string, Placed>>>>;
  contexts?: Readonly<Record<string, number>>;
};

export class Module<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  constructor({ component, analysis, manifest, contexts }: ModuleOptions) {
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
      new Installation({
        component,
        manifest: placements,
        schema: new Serialized(analysis),
        contexts,
      }),
      new Deployment(),
    );
  }
}
