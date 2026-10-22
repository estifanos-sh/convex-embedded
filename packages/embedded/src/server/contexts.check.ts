/**
 * Type-level checks of the replicated contexts, compiled by `vp check` and never run: a replicated
 * context is refused where a hosted one is expected, a hosted context passes for a helper typed on
 * the replicated tables it reads, and a helper generic over a table name reads as in Convex
 * (`docs/content/guide/functions`).
 */
import {
  defineTable,
  type TableNamesInDataModel,
  type DataModelFromSchemaDefinition,
  type GenericMutationCtx,
  type GenericQueryCtx,
} from "convex/server";
import { v, type GenericId } from "convex/values";

import { e } from "../schema/values";
import { defineEmbeddedSchema, type ReplicatedDataModel } from "../schema/define";
import { replicatedTable } from "../schema/table";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "./replicated";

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
  for (const event of events) if (event.kind === "posted") void (event.amount satisfies number);
}
