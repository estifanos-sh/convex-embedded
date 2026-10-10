import type { TableNamesInDataModel } from "convex/server";

import type { ComponentApi } from "../component/_generated/component";
import type { EmbeddedSchema, MergeField, ReplicatedDataModel } from "../schema/define";
import { Page } from "./page";
import { Pull } from "./pull";
import { Push } from "./push";
import type { FunctionManifest } from "./query";
import { Installation } from "./installation";
import { Replicated } from "./replicated";
import { Revisions } from "./revisions";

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
export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> {
  readonly #installation: Installation;
  readonly replicated: Replicated<ReplicatedDataModel<Schema>>;
  readonly pull: Pull["query"];
  readonly push: Push["mutation"];
  /** The hosted endpoint a replica opens, re-runs and closes the pages it holds through. */
  readonly page: Page["mutation"];
  constructor(options: DefineEmbeddedOptions<Schema>) {
    const installation = new Installation(options);
    this.#installation = installation;
    this.replicated = new Replicated(installation);
    this.pull = new Pull(installation).query;
    this.push = new Push(installation).mutation;
    this.page = new Page(installation).mutation;
    // The transport endpoints run on the deployment but are no application function: the bundler
    // leaves them out of the manifest, so the module exporting them stays importable by device
    // code beside the replicated builders.
    for (const endpoint of [this.pull, this.push, this.page])
      Object.assign(endpoint, { __embeddedPlacement: "transport" });
  }

  /**
   * The revisions of one replicated table, as helpers the application calls from inside its own
   * replicated queries and mutations after checking access: `create` retains the row's values as
   * they stand, `get` and `list` read what is retained, `restore` patches a retained revision's
   * values back over the row, and `remove` deletes one, which is how a revision leaves: nothing
   * else collects it. None is a function of its own, so a
   * revision is reached only through the application's authorization.
   *
   * @example
   * ```ts
   * const history = embedded.revisions("documents");
   * export const restore = replicated.mutation({
   *   args: { id: v.id("documents"), revId: v.string() },
   *   handler: async (ctx, { id, revId }) => {
   *     await authorize(ctx, id);
   *     return await history.restore(ctx, id, revId);
   *   },
   * });
   * ```
   */
  readonly revisions = <Table extends TableNamesInDataModel<ReplicatedDataModel<Schema>>>(
    table: Table,
  ): Revisions<ReplicatedDataModel<Schema>, Table> => new Revisions(table, this.#installation);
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
