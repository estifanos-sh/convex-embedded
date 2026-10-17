import type { ComponentApi } from "../component/_generated/component";
import type { EmbeddedSchema, MergeField } from "../schema/define";
import { Deployment } from "./deployment";
import { Installation } from "./installation";
import { Page } from "./page";
import { Pull } from "./pull";
import { Push } from "./push";
import type { FunctionManifest } from "./query";
import { Surface } from "./surface";

export type EmbeddedComponent = ComponentApi<string | undefined>;
export type MergeFields = ReadonlyMap<string, ReadonlyMap<string, MergeField>>;

/**
 * Application bindings required to expose an embedded Convex surface.
 *
 * @typeParam Schema The placement-aware schema used by the app.
 * @remarks
 * `manifest` restricts device execution to functions discovered by the bundler.
 */
export type DefineEmbeddedOptions<Schema extends EmbeddedSchema> = {
  component: EmbeddedComponent;
  manifest?: FunctionManifest;
  schema: Schema;
};

/**
 * The server builders and transport functions of one embedded application: `replicated` for
 * functions that can execute on a device, `revisions` for the helpers over a table's retained rows,
 * and the `pull`, `push` and `page` endpoints a client replicates through.
 *
 * @typeParam Schema The schema supplied to {@link defineEmbedded}.
 */
export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> extends Surface<Schema> {
  readonly pull: Pull["query"];
  readonly push: Push["mutation"];
  /** The hosted endpoint a replica opens, re-runs and closes the pages it holds through. */
  readonly page: Page["mutation"];
  constructor(options: DefineEmbeddedOptions<Schema>) {
    const installation = new Installation(options);
    super(installation, new Deployment());
    this.pull = new Pull(installation).query;
    this.push = new Push(installation).mutation;
    this.page = new Page(installation).mutation;
    // The transport endpoints run on the deployment alone and are no application function: the
    // bundler leaves them out of the manifest, and a device's build reads this module as the
    // device entry (`device/define.ts`), which has none.
    for (const endpoint of [this.pull, this.push, this.page])
      Object.assign(endpoint, { __embeddedPlacement: "transport" });
  }
}

/**
 * Creates the replicated and synchronization functions for an embedded app. A plain Convex
 * function is hosted.
 *
 * @typeParam Schema The placement-aware application schema.
 * @param options Component, schema, and optional function manifest bindings.
 * @returns Builders for application functions plus the pull, push, and page endpoints.
 * @example
 * ```ts
 * const embedded = defineEmbedded({ component, schema, manifest });
 * export const { pull, push, replicated } = embedded;
 * ```
 */
export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
