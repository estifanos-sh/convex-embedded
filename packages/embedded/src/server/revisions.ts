import { paginationOptsValidator } from "convex/server";
import type {
  GenericDataModel,
  PaginationOptions,
  RegisteredMutation,
  RegisteredQuery,
  TableNamesInDataModel,
} from "convex/server";
import { v, type GenericId, type Infer } from "convex/values";

import {
  revisionOriginValidator,
  revisionPageValidator,
  revisionStatusValidator,
  revisionValidator,
  type EmbeddedRevision,
} from "../contract/revision";
import type { EmbeddedComponent } from "./installation";
import type { Remote } from "./remote";

/**
 * The revision functions of one replicated table, ready to export from a module: `create`
 * retains the row as it stands, `get` and `list` read what is retained, `restore` writes a
 * retained revision back over the row, and `remove` deletes one.
 *
 * @typeParam DataModel The server data model of the application schema.
 * @typeParam Table The revisioned table.
 * @example
 * ```ts
 * export const { create, get, list, restore, remove } = revisions("documents");
 * ```
 */
export class Revisions<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> {
  readonly create: RegisteredMutation<
    "public",
    { id: GenericId<Table> },
    Promise<EmbeddedRevision>
  >;
  readonly get: RegisteredQuery<
    "public",
    { id: GenericId<Table>; revId: string },
    Promise<EmbeddedRevision | null>
  >;
  readonly list: RegisteredQuery<
    "public",
    {
      where?: {
        id?: GenericId<Table>;
        origin?: EmbeddedRevision["origin"];
        status?: EmbeddedRevision["status"];
        createdBefore?: number;
      };
      paginationOpts: PaginationOptions;
    },
    Promise<Infer<typeof revisionPageValidator>>
  >;
  readonly restore: RegisteredMutation<
    "public",
    { id: GenericId<Table>; revId: string },
    Promise<EmbeddedRevision>
  >;
  readonly remove: RegisteredMutation<
    "public",
    { id: GenericId<Table>; revId: string; numItems: number },
    Promise<{ deleted: number; isDone: boolean }>
  >;

  constructor(remote: Remote<DataModel>, { rev }: EmbeddedComponent, table: Table) {
    this.create = remote.mutation({
      args: { id: v.id(table) },
      returns: revisionValidator,
      handler: async (ctx, args) => {
        const document = await ctx.db.get(args.id);
        if (!document) throw new Error(`${table} row not found.`);
        const { _id, _creationTime, ...value } = document;
        return await ctx.runMutation(rev.create, { table, rowId: args.id, value, deleted: false });
      },
    });
    this.get = remote.query({
      args: { id: v.id(table), revId: v.string() },
      returns: v.union(revisionValidator, v.null()),
      handler: async (ctx, args) =>
        await ctx.runQuery(rev.get, { table, rowId: args.id, revId: args.revId }),
    });
    this.list = remote.query({
      args: {
        where: v.optional(
          v.object({
            id: v.optional(v.id(table)),
            origin: v.optional(revisionOriginValidator),
            status: v.optional(revisionStatusValidator),
            createdBefore: v.optional(v.number()),
          }),
        ),
        paginationOpts: paginationOptsValidator,
      },
      returns: revisionPageValidator,
      handler: async (ctx, args) => {
        const { id, ...where } = args.where ?? {};
        return await ctx.runQuery(rev.list, {
          where: { table, ...where, ...(id === undefined ? {} : { rowId: id }) },
          paginationOpts: args.paginationOpts,
        });
      },
    });
    // A remote handler's row is its plain columns; the collaborative fields are restored by the
    // component, and read back through a replicated query once the restore has settled.
    this.restore = remote.mutation({
      args: { id: v.id(table), revId: v.string() },
      returns: revisionValidator,
      handler: async (ctx, args) => {
        if (!(await ctx.db.get(args.id))) throw new Error(`${table} row not found.`);
        const revision = await ctx.runMutation(rev.restore, {
          table,
          rowId: args.id,
          revId: args.revId,
        });
        if (revision.deleted) throw new Error("A deleted revision is not restorable here.");
        await ctx.db.replace(args.id, revision.value);
        return revision;
      },
    });
    this.remove = remote.mutation({
      args: { id: v.id(table), revId: v.string(), numItems: v.number() },
      returns: v.object({ deleted: v.number(), isDone: v.boolean() }),
      handler: async (ctx, args) =>
        await ctx.runMutation(rev.remove, {
          table,
          rowId: args.id,
          revId: args.revId,
          numItems: args.numItems,
        }),
    });
  }
}
