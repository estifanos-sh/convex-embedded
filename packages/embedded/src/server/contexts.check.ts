/**
 * Type-level checks of the replicated contexts, compiled by `vp check` and never run: a replicated
 * context is refused where a hosted one is expected, a hosted context passes for a helper typed on
 * the replicated tables it reads, a helper generic over a table name reads as in Convex
 * (`docs/content/guide/functions`), and so does one generic over the data model.
 */
import { customMutation, customQuery } from "convex-helpers/server/customFunctions";
import {
  defineTable,
  type TableNamesInDataModel,
  type DataModelFromSchemaDefinition,
  type DocumentByName,
  type GenericDataModel,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type WithoutSystemFields,
} from "convex/server";
import { v, type GenericId } from "convex/values";

import { e } from "../schema/values";
import { defineEmbeddedSchema, type ReplicatedDataModel } from "../schema/define";
import { replicatedTable } from "../schema/table";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx, Replicated } from "./replicated";

const schema = defineEmbeddedSchema({
  notes: replicatedTable({ body: v.string() }).index("by_body", ["body"]),
  events: replicatedTable(
    v.union(
      v.object({ kind: v.literal("posted"), amount: v.number(), note: v.id("notes") }),
      v.object({ kind: v.literal("voided"), note: v.id("notes") }),
    ),
  ).index("by_note", ["note"]),
  pages: replicatedTable({ title: e.text(), slug: v.string() }),
  secrets: defineTable({ value: v.string() }),
});
type Full = DataModelFromSchemaDefinition<typeof schema>;
type Replica = ReplicatedDataModel<typeof schema>;

declare function readFull(ctx: Pick<GenericQueryCtx<Full>, "db">): Promise<void>;
declare function writeFull(ctx: Pick<GenericMutationCtx<Full>, "db">): Promise<void>;
type Shared = Pick<Replica, "notes" | "events">;
declare function readShared(ctx: Pick<EmbeddedQueryCtx<Shared>, "db">): Promise<void>;
declare function writeShared(ctx: Pick<EmbeddedMutationCtx<Shared>, "db">): Promise<void>;
declare function readPages(
  ctx: Pick<EmbeddedQueryCtx<Pick<Replica, "pages">>, "db">,
): Promise<void>;
declare const query: EmbeddedQueryCtx<Replica>;
declare const mutation: EmbeddedMutationCtx<Replica>;
declare const hostedQuery: GenericQueryCtx<Full>;
declare const hostedMutation: GenericMutationCtx<Full>;

async function scan<Table extends TableNamesInDataModel<Replica>>(
  ctx: EmbeddedQueryCtx<Replica>,
  table: Table,
  id: GenericId<Table>,
): Promise<number> {
  const rows = await ctx.db.query(table).collect();
  const row = await ctx.db.get(id);
  return rows.length + (row === null ? 0 : 1) + (ctx.db.normalizeId(table, id) === null ? 0 : 1);
}

export async function contexts(): Promise<void> {
  // @ts-expect-error a replicated query cannot reach a hosted-only table
  await readFull(query);
  // @ts-expect-error a replicated mutation cannot reach a hosted-only table
  await writeFull(mutation);
  // @ts-expect-error a replicated mutation cannot reach a hosted-only table
  await readFull(mutation);
  // @ts-expect-error a query's database does not write
  await writeShared(query);
  await readShared(query);
  await readShared(mutation);
  await writeShared(mutation);
  await readShared(hostedQuery);
  await readShared(hostedMutation);
  await writeShared(hostedMutation);
  await readPages(query);
  // @ts-expect-error not a replicated table
  await mutation.db.insert("secrets", { value: "" });
  const note = await mutation.db.insert("notes", { body: "" });
  await mutation.db.insert("events", { kind: "posted", amount: 1, note });
  // @ts-expect-error a voided event declares no amount
  await mutation.db.insert("events", { kind: "voided", amount: 1, note });
  const events = await query.db
    .query("events")
    .withIndex("by_note", (range) => range.eq("note", note))
    .collect();
  const either: "notes" | "events" = events.length > 0 ? "events" : "notes";
  await query.db.query(either).collect();
  await scan(query, "notes", note);
  for (const event of events) if (event.kind === "posted") event.amount satisfies number;
}

export async function generic<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
>(
  replicated: Replicated<DataModel>,
  query: EmbeddedQueryCtx<DataModel>,
  mutation: EmbeddedMutationCtx<DataModel>,
  hostedQuery: GenericQueryCtx<DataModel>,
  hostedMutation: GenericMutationCtx<DataModel>,
  table: Table,
  value: WithoutSystemFields<DocumentByName<DataModel, Table>>,
): Promise<number> {
  const asHosted: GenericQueryCtx<DataModel> = query;
  const asHostedMutation: GenericMutationCtx<DataModel> = mutation;
  const asReplicated: EmbeddedQueryCtx<DataModel> = hostedQuery;
  const asReplicatedMutation: EmbeddedMutationCtx<DataModel> = hostedMutation;
  const asQuery: EmbeddedQueryCtx<DataModel> = mutation;
  // @ts-expect-error a query's database does not write
  const asMutation: EmbeddedMutationCtx<DataModel> = query;
  const wrappedQuery = customQuery(replicated.query, {
    args: {},
    input: async () => ({ ctx: {}, args: {} }),
  });
  const wrappedMutation = customMutation(replicated.internalMutation, {
    args: {},
    input: async () => ({ ctx: {}, args: {} }),
  });
  const id = await mutation.db.insert(table, value);
  await mutation.db.patch(id, {});
  const rows = await query.db.query(table).collect();
  const row = await query.db.get(id);
  const normalized = query.db.normalizeId(table, id);
  [
    asHosted,
    asHostedMutation,
    asReplicated,
    asReplicatedMutation,
    asQuery,
    asMutation,
  ] satisfies unknown[];
  [wrappedQuery, wrappedMutation] satisfies unknown[];
  return rows.length + (row === null ? 0 : 1) + (normalized === null ? 0 : 1);
}
