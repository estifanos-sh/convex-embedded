import type {
  DocumentByName,
  GenericDataModel,
  PaginationOptions,
  PaginationResult,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { GenericId } from "convex/values";

import type { EmbeddedRowRevision } from "../contract/revision";
import { hostedError } from "../lib/error";
import type { Installation } from "./installation";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "./replicated";
import { Restored } from "./restored";
import type {
  Kept,
  Newest,
  Patch,
  Replayed,
  Restore,
  Replicas,
  Scope,
  Content,
  Helpers,
} from "../../../../docs/spec/mutations/revisions.yaml";

export type Revision<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> = Omit<EmbeddedRowRevision, "rowId" | "value"> & {
  rowId: GenericId<Table>;
  value?: WithoutSystemFields<DocumentByName<DataModel, Table>>;
};

/** {@link Helpers} */
export class Revisions<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> {
  constructor(
    private readonly table: Table,
    private readonly installation: Installation,
  ) {}

  /** {@link Content} */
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

  /** {@link Replicas} */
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

  /** {@link Newest} */
  async newest(
    ctx: EmbeddedQueryCtx<DataModel>,
    ids: readonly GenericId<Table>[],
  ): Promise<(Revision<DataModel, Table> | null)[]> {
    if (ids.length === 0) return [];
    const found = await ctx.runQuery(this.installation.component.rev.newest, {
      table: this.table,
      rowIds: ids.map((id) => this.#id(ctx, id)),
    });
    return ids.map((id, at) => {
      const held = found[at];
      return held === undefined || held === null ? null : { ...held, rowId: id };
    });
  }

  /** {@link Scope} */
  async scoped(
    ctx: EmbeddedQueryCtx<DataModel>,
    scope: GenericId<TableNamesInDataModel<DataModel>>,
  ): Promise<Revision<DataModel, Table> | null> {
    const held = await ctx.runQuery(this.installation.component.rev.scoped, {
      table: this.table,
      scope,
    });
    const rowId = held === null ? null : ctx.db.normalizeId(this.table, held.rowId);
    return held === null || rowId === null ? null : { ...held, rowId };
  }

  /** {@link Restore}, {@link Patch} */
  async restore(
    ctx: EmbeddedMutationCtx<DataModel>,
    id: GenericId<Table>,
    revId: string,
  ): Promise<Revision<DataModel, Table>> {
    const current = await ctx.db.get(this.#id(ctx, id));
    if (!current) throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${this.table} row not found.`);
    /** {@link Replayed} */
    const revision = await ctx.runMutation(this.installation.component.rev.restore, {
      table: this.table,
      rowId: id,
      revId,
    });
    if (revision.deleted) {
      await ctx.db.delete(id);
      return { ...revision, rowId: id };
    }
    /** {@link Patch} */
    const merged = this.installation.mergeFields.get(this.table);
    const cleared = revision.clears ?? Object.keys(current).filter((key) => !key.startsWith("_"));
    if (revision.value !== undefined)
      await ctx.db.patch(id, {
        ...Object.fromEntries(
          cleared.filter((key) => !merged?.has(key)).map((key) => [key, undefined]),
        ),
        ...revision.value,
        ...new Restored(current, new Set(merged?.keys())).fields(revision.value),
      });
    return { ...revision, rowId: id };
  }

  /** {@link Kept} */
  async remove(
    ctx: EmbeddedMutationCtx<DataModel>,
    id: GenericId<Table>,
    revId: string,
  ): Promise<null> {
    return await ctx.runMutation(this.installation.component.rev.remove, {
      revId,
      of: { subject: "row", table: this.table, rowId: this.#id(ctx, id) },
    });
  }

  #id(ctx: EmbeddedQueryCtx<DataModel>, id: GenericId<Table>): GenericId<Table> {
    if (ctx.db.normalizeId(this.table, id) === null)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${id} is not an id of ${this.table}.`);
    return id;
  }
}
