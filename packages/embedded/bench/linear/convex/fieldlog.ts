import {
  makeFunctionReference,
  paginationOptsValidator,
  mutationGeneric,
  queryGeneric,
  type DataModelFromSchemaDefinition,
  type MutationBuilder,
  type QueryBuilder,
} from "convex/server";
import { v } from "convex/values";

import { components } from "./mount";
import { LOG_PAGE } from "../../../src/component/sequenced/log";
import { Writer } from "../../../src/sequence/writer";
import { Row } from "../../../src/sequence/fold/row";
import { Frontier } from "../../../src/sequence/fold/frontier";
import schema from "./schema";

type Model = DataModelFromSchemaDefinition<typeof schema>;
const mutation: MutationBuilder<Model, "public"> = mutationGeneric;
const query: QueryBuilder<Model, "public"> = queryGeneric;

const SETTLE = "_embedded/transport/_settle:run";

/** A page of the settles scheduled since `since` still pending or running: Convex keeps finished jobs for days. */
export const busy = query({
  args: { since: v.number(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { since, paginationOpts }) => {
    const { page, continueCursor, isDone } = await ctx.db.system
      .query("_scheduled_functions")
      .withIndex("by_creation_time", (q) => q.gte("_creationTime", since))
      .paginate(paginationOpts);
    const count = page.filter(
      ({ name, state }) =>
        name.endsWith("_settle.js:run") &&
        (state.kind === "pending" || state.kind === "inProgress"),
    ).length;
    return { count, continueCursor, isDone };
  },
});

export const kick = mutation({
  args: { table: v.string(), rowId: v.string(), field: v.string(), ref: v.string() },
  handler: async (ctx, { table, rowId }) => {
    await ctx.scheduler.runAfter(0, makeFunctionReference<"mutation">(SETTLE), { table, rowId });
    return null;
  },
});

export const control = query({
  args: { field: v.string() },
  handler: (ctx, { field }) => ctx.runQuery(components.embedded.fields.control, { field }),
});

/** Whether a view of nothing stands below the field's floor: the floor has moved. */
export const below = query({
  args: { field: v.string() },
  handler: async (ctx, { field }) =>
    (
      await ctx.runQuery(components.embedded.fields.view, {
        entered: true,
        fields: [
          {
            field,
            kind: { kind: "text" },
            row: new Row(Writer.replica("dd".repeat(16)), 1, 0, new Frontier([]), [])
              .encode()
              .slice().buffer,
          },
        ],
        inserting: [],
      })
    ).fields[0]?.below === true,
});

/** A field's log past `cursor`, one tail as a `rows` read's follow reads it, bound by `upTo`. */
export const tail = query({
  args: { field: v.string(), cursor: v.any(), upTo: v.optional(v.int64()) },
  handler: async (ctx, { field, cursor, upTo }) => {
    const [read] = await ctx.runQuery(components.embedded.fields.tails, {
      fields: [{ field, cursor, ...(upTo === undefined ? {} : { upTo }) }],
      room: LOG_PAGE,
    });
    return read ?? null;
  },
});
