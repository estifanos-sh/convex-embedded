import type {
  DocumentByName,
  GenericDataModel,
  PaginationOptions,
  PaginationResult,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { GenericId } from "convex/values";

import type { EmbeddedRevision } from "../contract/revision";
import { hostedError } from "../lib/error";
import type { Installation } from "./installation";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "./replicated";
import { Restored } from "./restored";

/** A retained revision of one table's row: its row named by the table's id, its value typed as it. */
export type Revision<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> = Omit<EmbeddedRevision, "rowId" | "value"> & {
  rowId: GenericId<Table>;
  value?: WithoutSystemFields<DocumentByName<DataModel, Table>>;
};

/**
 * The retained revisions of one replicated table, read and written from inside the application's
 * own replicated queries and mutations, which decide who may: the library registers no function
 * of its own, so nothing reaches a revision that the application's handler does not hand it.
 * Called from a replicated function, each runs on a device as on the deployment, and a restore
 * replays as the ordinary replicated mutation that called it.
 *
 * Each refuses an `id` of another table with a `ConvexError` whose `data.code` is
 * `EMBEDDED_INVALID_ARGUMENT`. See `/features/revisions`.
 *
 * @typeParam DataModel The replicated data model of the application schema.
 * @typeParam Table The table whose rows' revisions this reads and writes.
 */
export class Revisions<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> {
  constructor(
    private readonly table: Table,
    private readonly installation: Installation,
  ) {}

  /**
   * Retains the row's values as they stand, collaborative ones as a read renders them, under the
   * content address of that state: a state of the row already retained is that revision.
   *
   * @throws A `ConvexError` with `data.code` `EMBEDDED_INVALID_ARGUMENT` when `id` names no row of
   * this table.
   */
  async create(
    ctx: EmbeddedMutationCtx<DataModel>,
    id: GenericId<Table>,
  ): Promise<Revision<DataModel, Table>> {
    const document = await ctx.db.get(this.#id(ctx, id));
    if (!document) throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${this.table} row not found.`);
    const value = Object.fromEntries(
      Object.entries(document).filter(([key]) => !key.startsWith("_")),
    );
    const created = await ctx.runMutation(this.installation.component.rev.create, {
      table: this.table,
      rowId: id,
      value,
      deleted: false,
    });
    return { ...created, rowId: id };
  }

  /** One retained revision of the row, or `null`. */
  async get(
    ctx: EmbeddedQueryCtx<DataModel>,
    id: GenericId<Table>,
    revId: string,
  ): Promise<Revision<DataModel, Table> | null> {
    const held = await ctx.runQuery(this.installation.component.rev.get, {
      table: this.table,
      rowId: this.#id(ctx, id),
      revId,
    });
    return held === null ? null : { ...held, rowId: id };
  }

  /**
   * One page of the row's revisions, newest first. A page of a replicated query that reads it
   * discloses each revision it returns, so every replica holding the page holds them offline.
   */
  async list(
    ctx: EmbeddedQueryCtx<DataModel>,
    id: GenericId<Table>,
    paginationOpts: PaginationOptions,
  ): Promise<PaginationResult<Revision<DataModel, Table>>> {
    const listed = await ctx.runQuery(this.installation.component.rev.list, {
      where: { table: this.table, rowId: this.#id(ctx, id) },
      paginationOpts,
    });
    return { ...listed, page: listed.page.map((held) => ({ ...held, rowId: id })) };
  }

  /**
   * Writes a retained revision's values back over the row with `ctx.db.patch` (or deletes it),
   * keeping the row as it stood as a `displaced` revision. A plain field the revision leaves out is
   * cleared; a collaborative one is written as a new edit against the field as it stands, so what
   * landed since stays where the revision does not touch it.
   *
   * @throws A `ConvexError` with `data.code` `EMBEDDED_INVALID_ARGUMENT` when `id` names no row of
   * this table.
   */
  async restore(
    ctx: EmbeddedMutationCtx<DataModel>,
    id: GenericId<Table>,
    revId: string,
  ): Promise<Revision<DataModel, Table>> {
    const current = await ctx.db.get(this.#id(ctx, id));
    if (!current) throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${this.table} row not found.`);
    // The restore is taken first: a device's replay carries a refused write the deployment never
    // held, and the restore is what answers it.
    const revision = await ctx.runMutation(this.installation.component.rev.restore, {
      table: this.table,
      rowId: id,
      revId,
    });
    if (revision.deleted) {
      await ctx.db.delete(id);
      return { ...revision, rowId: id };
    }
    // A revision is written again as a new write: a patch of its values, every plain field it
    // leaves out cleared, and each collaborative value diffed against the field as it stands now,
    // so what landed since stays where the value does not touch it.
    const merged = this.installation.mergeFields.get(this.table);
    if (revision.value !== undefined)
      await ctx.db.patch(id, {
        ...Object.fromEntries(
          Object.keys(current)
            .filter((key) => !key.startsWith("_") && !merged?.has(key))
            .map((key) => [key, undefined]),
        ),
        ...revision.value,
        ...Restored.fields(revision.value, current, new Set(merged?.keys())),
      });
    return { ...revision, rowId: id };
  }

  /** Deletes a retained revision; removing the active one throws `EMBEDDED_INVALID_ARGUMENT`, an unknown id returns null. Nothing else removes a revision. */
  async remove(
    ctx: EmbeddedMutationCtx<DataModel>,
    id: GenericId<Table>,
    revId: string,
  ): Promise<null> {
    return await ctx.runMutation(this.installation.component.rev.remove, {
      table: this.table,
      rowId: this.#id(ctx, id),
      revId,
    });
  }

  /** The id, refused unless it names a row of this table, as `v.id(table)` refuses it. */
  #id(ctx: EmbeddedQueryCtx<DataModel>, id: GenericId<Table>): GenericId<Table> {
    if (ctx.db.normalizeId(this.table, id) === null)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${id} is not an id of ${this.table}.`);
    return id;
  }
}
