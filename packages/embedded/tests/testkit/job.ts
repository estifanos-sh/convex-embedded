import type { GenericMutationCtx } from "convex/server";

import { transactionMetrics } from "./context";
import { api } from "../../src/component/_generated/api";
import type { DataModel } from "../../src/component/_generated/dataModel";
import { component as componentApi, path, protocol, reference } from "./component";

/** The component functions a mutation no device ran reaches, as its installation names them. */
export const jobComponent = componentApi({
  protocol: {
    writer: protocol("writer"),
    cut: protocol("cut"),
    locate: protocol("locate"),
    preview: protocol("preview"),
    edit: protocol("edit"),
    write: protocol("write"),
    detach: protocol("detach"),
    materialize: protocol("materialize"),
    causalRead: protocol("causalRead"),
    pull: protocol("pull"),
  },
  rows: { changed: reference("components/embedded/rows:changed") },
  rev: { restore: reference("components/embedded/rev:restore") },
});

type Row = { readonly _id: string } & Record<string, unknown>;

/**
 * The context of an application function no device ran, whose component calls land in `ctx`'s
 * transaction: a handler run inside `host.convex.run` commits or rolls back with every call it
 * made, as a Convex mutation and the component calls it makes do.
 */
export class Job {
  readonly changed: unknown[] = [];
  /** The rows the job inserted, in order, each under the next id of its table. */
  readonly inserted: Row[] = [];

  constructor(
    private readonly ctx: GenericMutationCtx<DataModel>,
    private readonly rows: readonly Row[],
    private readonly name = "jobs:tally",
    private readonly visibility: "internal" | "public" = "internal",
  ) {}

  /**
   * `row` as the deployment's row holds it: each collaborative field the component holds history
   * for carries its rendered value, as the copy every landing writes into the row would.
   */
  static async #stored(ctx: GenericMutationCtx<DataModel>, row: Row): Promise<Row> {
    const [table] = row._id.split(":");
    if (table === undefined) return row;
    const fields = (
      await ctx.db
        .query("fields")
        .withIndex("by_table_and_rowid_and_field", (q) => q.eq("table", table).eq("rowId", row._id))
        .collect()
    ).map(({ field }) => field);
    if (fields.length === 0) return row;
    const [read] = await ctx.runQuery(api.protocol.materialize, {
      rows: [{ table, rowId: row._id, fields }],
    });
    return { ...row, ...read?.values };
  }

  get context() {
    const { ctx, rows, name, visibility, changed, inserted } = this;
    return {
      auth: { getUserIdentity: async () => null },
      db: {
        get: async (_table: string, id?: string) => {
          const found = [...rows, ...inserted].find((row) => row._id === (id ?? _table));
          return found === undefined ? null : await Job.#stored(ctx, found);
        },
        insert: async (table: string, value: Record<string, unknown>) => {
          const _id = `${table}:new${inserted.length}`;
          inserted.push({ ...value, _id, _creationTime: 1 });
          return _id;
        },
        patch: async () => undefined,
        normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
      },
      meta: {
        getFunctionMetadata: async () => ({
          name,
          componentPath: "",
          type: "mutation" as const,
          visibility,
        }),
        getRequestMetadata: async () => ({ requestId: "request-1" }),
        getTransactionMetrics: transactionMetrics,
      },
      runQuery: async (called: unknown, args: never) => {
        const at = path(called) ?? "";
        if (at.endsWith("protocol:writer")) return await ctx.runQuery(api.protocol.writer, args);
        if (at.endsWith("protocol:cut")) return await ctx.runQuery(api.protocol.cut, args);
        if (at.endsWith("protocol:locate")) return await ctx.runQuery(api.protocol.locate, args);
        if (at.endsWith("protocol:preview")) return await ctx.runQuery(api.protocol.preview, args);
        if (at.endsWith("protocol:materialize"))
          return await ctx.runQuery(api.protocol.materialize, args);
        return [];
      },
      runMutation: async (called: unknown, args: never) => {
        const at = path(called) ?? "";
        if (at.endsWith("rows:changed")) {
          changed.push(args);
          return null;
        }
        if (at.endsWith("protocol:edit")) return await ctx.runMutation(api.protocol.edit, args);
        if (at.endsWith("protocol:write")) return await ctx.runMutation(api.protocol.write, args);
        if (at.endsWith("protocol:detach")) return await ctx.runMutation(api.protocol.detach, args);
        throw new Error(`unexpected ${at}`);
      },
    };
  }
}
