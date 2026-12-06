import type { ComponentApi } from "../component/_generated/component";
import { EmbeddedDefinitionError } from "../lib/error";
import { encodeAnalysis } from "../schema/analysis";
import type { EmbeddedSchema, MergeField } from "../schema/define";
import { decodeContexts, decodeStamp } from "../schema/stamp";
import { Computed } from "./computed";
import { Deployment } from "./deployment";
import { Installation } from "./installation";
import { Listed } from "./listed";
import { Pull } from "./pull";
import { Push } from "./push";
import type { FunctionManifest } from "./query";
import { Surface } from "./surface";
import type { Drift } from "../../../../docs/engineering/size.yaml";

export type EmbeddedComponent = ComponentApi<string | undefined>;
export type MergeFields = ReadonlyMap<string, ReadonlyMap<string, MergeField>>;

/**
 * Application bindings required to expose an embedded Convex surface.
 *
 * @typeParam Schema The placement-aware schema used by the app.
 */
export type DefineEmbeddedOptions<Schema extends EmbeddedSchema> = {
  /** The installed component: `components.embedded`, after `app.use(embedded)` in `convex.config.ts`. */
  component: EmbeddedComponent;
  /**
   * `embeddedManifest` from the generated `convex/_embedded/contract.ts`: the functions the
   * bundler found a device may run, and so the only ones a device's write replays through.
   */
  manifest?: FunctionManifest;
  /** The schema {@link defineEmbeddedSchema} returned, as `convex/schema.ts` exports it. */
  schema: Schema;
};

/**
 * The server builders and transport functions of one embedded application: `replicated` for
 * functions that can execute on a device, `revisions` for the helpers over a table's retained rows,
 * the `pull` and `push` endpoints a client replicates through, and `listed`, which a relay admits
 * devices by.
 *
 * @typeParam Schema The schema supplied to {@link defineEmbedded}.
 */
export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  /** The hosted endpoint a replica reads through; export it from `convex/embedded.ts` as `pull`. */
  readonly pull: Pull["query"];
  /**
   * The hosted endpoint a replica pushes its writes and files through; export it from
   * `convex/embedded.ts` as `push`.
   */
  readonly push: Push["mutation"];
  /**
   * Whether the deployment's directory lists a device key, which the relay you run for the
   * deployment subscribes to for each connection; export it from `convex/embedded.ts` as `listed`.
   */
  readonly listed: Listed["query"];
  /** @throws `EMBEDDED_DEFINITION` when the schema is not the one the builders were generated from ({@link Drift}). */
  constructor(options: DefineEmbeddedOptions<Schema>) {
    const written = decodeStamp(options.manifest);
    if (
      written !== undefined &&
      JSON.stringify(written) !== JSON.stringify(encodeAnalysis(options.schema.analysis))
    )
      throw new EmbeddedDefinitionError(
        "convex/schema.ts changed since the bundler wrote convex/_embedded/: rebuild to regenerate them.",
      );
    const installation = new Installation({
      ...options,
      schema: new Computed(options.schema),
      contexts: decodeContexts(options.manifest),
    });
    super(installation, new Deployment());
    this.pull = new Pull(installation).query;
    this.push = new Push(installation).mutation;
    this.listed = new Listed(installation).query;
    // The transport endpoints run on the deployment alone and are no application function: the
    // bundler leaves them out of the manifest, and a device's build reads this module as the
    // device entry (`device/define.ts`), which has none.
    for (const endpoint of [this.pull, this.push, this.listed])
      Object.assign(endpoint, { __embeddedPlacement: "transport" });
  }
}

/**
 * Creates the endpoints an embedded app replicates through, in `convex/embedded.ts`. A module
 * takes its builders, `replicated` and `revisions`, from its generated
 * `convex/_embedded/<module>.ts`, and the device-only builders, `local`, from the generated
 * `convex/_embedded/local.ts`; a plain Convex function is hosted. See `/guide/functions`.
 *
 * @typeParam Schema The placement-aware application schema.
 * @param options Component, schema, and optional function manifest bindings.
 * @returns The pull, push and listed endpoints, which the module must export under those names.
 * @example
 * ```ts
 * const embedded = defineEmbedded({
 *   component: components.embedded,
 *   manifest: embeddedManifest,
 *   schema,
 * });
 *
 * export const { push, pull, listed } = embedded;
 * ```
 */
export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
