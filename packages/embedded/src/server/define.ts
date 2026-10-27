import type { ComponentApi } from "../component/_generated/component";
import type { EmbeddedSchema, MergeField } from "../schema/define";
import { Deployment } from "./deployment";
import { Installation } from "./installation";
import { Page } from "./page";
import { Pull } from "./pull";
import { Push } from "./push";
import type { FunctionManifest } from "./query";
import { Surface } from "./surface";
import { Versions } from "./versions";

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
   * `embeddedManifest` from the generated `convex/embedded.generated.ts`: the functions the
   * bundler found a device may run, and so the only ones a device's write replays through.
   */
  manifest?: FunctionManifest;
  /** The schema {@link defineEmbeddedSchema} returned, as `convex/schema.ts` exports it. */
  schema: Schema;
};

/**
 * The server builders and transport functions of one embedded application: `replicated` for
 * functions that can execute on a device, `revisions` for the helpers over a table's retained rows,
 * the `pull`, `push` and `page` endpoints a client replicates through, and the `version`, `retire`
 * and `hits` internal functions that keep a searched collaborative text's versions.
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
   * The hosted endpoint a replica opens, re-runs and closes the pages it holds through; export it
   * from `convex/embedded.ts` as `page`.
   */
  readonly page: Page["mutation"];
  /**
   * The internal mutation the component writes a searched collaborative text's version through;
   * export it from `convex/embedded.ts` as `version`.
   */
  readonly version: Versions["version"];
  /**
   * The internal mutation the component deletes a searched collaborative text's versions through;
   * export it from `convex/embedded.ts` as `retire`.
   */
  readonly retire: Versions["retire"];
  /**
   * The internal query a replicated mutation's search reads a searched collaborative text's
   * versions through; export it from `convex/embedded.ts` as `hits`.
   */
  readonly hits: Versions["hits"];
  constructor(options: DefineEmbeddedOptions<Schema>) {
    const installation = new Installation(options);
    super(installation, new Deployment());
    this.pull = new Pull(installation).query;
    this.push = new Push(installation).mutation;
    this.page = new Page(installation).mutation;
    const versions = new Versions(installation);
    this.version = versions.version;
    this.retire = versions.retire;
    this.hits = versions.hits;
    // The transport endpoints run on the deployment alone and are no application function: the
    // bundler leaves them out of the manifest, and a device's build reads this module as the
    // device entry (`device/define.ts`), which has none.
    for (const endpoint of [this.pull, this.push, this.page, this.version, this.retire, this.hits])
      Object.assign(endpoint, { __embeddedPlacement: "transport" });
  }
}

/**
 * Creates the endpoints an embedded app replicates through, in `convex/embedded.ts`. A module
 * takes its builders, `replicated` and `revisions`, from its generated
 * `convex/_embedded/<module>.ts`, and the device-only builders, `local`, from the generated
 * `convex/embedded.generated.ts`; a plain Convex function is hosted. See `/guide/functions`.
 *
 * @typeParam Schema The placement-aware application schema.
 * @param options Component, schema, and optional function manifest bindings.
 * @returns The pull, push and page endpoints and the
 * version, retire and hits functions, which the module must export under those names.
 * @example
 * ```ts
 * const embedded = defineEmbedded({
 *   component: components.embedded,
 *   manifest: embeddedManifest,
 *   schema,
 * });
 *
 * export const { page, push, pull, version, retire, hits } = embedded;
 * ```
 */
export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
