import type { TableNamesInDataModel } from "convex/server";

import type { EmbeddedSchema, ReachedDataModel, ReplicatedDataModel } from "../schema/define";
import type { Installation } from "./installation";
import { Replicated, type Registrar } from "./replicated";
import { Revisions } from "./revisions";

/**
 * What every build of an embedded application reads: the replicated builders and the revision
 * helpers, over the application's installation. The deployment's `Embedded` adds the endpoints a
 * client replicates through.
 *
 * @typeParam Schema The schema supplied to `defineEmbedded`.
 */
export class Surface<Schema extends EmbeddedSchema = EmbeddedSchema> {
  readonly #installation: Installation;
  readonly replicated: Replicated<ReplicatedDataModel<Schema>, ReachedDataModel<Schema>>;

  constructor(installation: Installation, registrar: Registrar) {
    this.#installation = installation;
    this.replicated = new Replicated(installation, registrar);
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
   * import { replicated, revisions } from "./_embedded/documents";
   *
   * const history = revisions("documents");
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
