import {
  componentsGeneric,
  defineSchema,
  makeFunctionReference,
  mutationGeneric,
  type GenericDatabaseWriter,
  type GenericDataModel,
} from "convex/server";
import { ConvexError, v, type GenericId } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import componentSchema from "../../src/component/schema";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { child, component } from "./component";

/**
 * A notes app whose one replicated write sets a field of a row unless the row is locked, so a
 * replay reads `locked` and writes the field; the deployment's own jobs lock rows and set fields.
 */
export const schema = defineEmbeddedSchema({
  notes: replicatedTable({ a: v.number(), b: v.number(), locked: v.boolean() }),
  cards: replicatedTable({ title: e.text() }),
});

const hosted = defineSchema(schema.tables);
const references = componentsGeneric();
const embedded = defineEmbedded({ component: component(references["embedded"]), schema });

export type Field = "a" | "b";
type Note = { a: number; b: number; locked: boolean };

/** The write both a device and the deployment run: refused on a missing or locked row. */
export async function write(
  db: Pick<GenericDatabaseWriter<GenericDataModel>, "get" | "patch">,
  { id, field, value }: { id: GenericId<"notes">; field: Field; value: number },
): Promise<null> {
  const row = await db.get(id);
  if (row === null) throw new ConvexError("gone");
  if (row.locked === true) throw new ConvexError("locked");
  await db.patch(id, field === "a" ? { a: value } : { b: value });
  return null;
}

export const set = embedded.replicated.mutation({
  args: { id: v.id("notes"), field: v.union(v.literal("a"), v.literal("b")), value: v.number() },
  handler: async (ctx, args) => await write(ctx.db, args),
});

/**
 * Bumps `b` on a row that exists, and files a card in its place when it is gone: the run that
 * finds the row and the run that does not author different collaborative inserts.
 */
export const touch = embedded.replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row === null) await ctx.db.insert("cards", { title: "gone" });
    else await ctx.db.patch(id, { b: row.b + 1 });
    return null;
  },
});

/**
 * Files `notes` notes and `cards` cards titled `title`: a device whose run read other rows files
 * other rows, so its replay carries inserts the deployment's run does not make, or makes more of.
 */
export const file = embedded.replicated.mutation({
  args: { notes: v.number(), cards: v.number(), title: v.string() },
  handler: async (ctx, args) => {
    for (let index = 0; index < args.notes; index += 1)
      await ctx.db.insert("notes", { a: index, b: 0, locked: false });
    for (let index = 0; index < args.cards; index += 1)
      await ctx.db.insert("cards", { title: args.title });
    return null;
  },
});

/** Every note and card the deployment holds, each card with its title and lineage id. */
export const held = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const notes = (await ctx.db.query("notes").collect()).map((row) => row._id as string);
    const cards = (await ctx.db.query("cards").collect()).map((row) => row._id as string);
    const values = (await ctx.runQuery(child<"query">("protocol/materialize"), {
      rows: cards.map((rowId) => ({ table: "cards", rowId, fields: ["title"] })),
    })) as Array<{ values: { title?: string } }>;
    const lineages = (await ctx.runQuery(child<"query">("protocol/lineages"), {
      rows: cards.map((id) => ({ table: "cards", id })),
    })) as string[];
    return {
      notes,
      cards: cards.map((id, index) => ({
        id,
        title: values[index]?.values.title ?? "",
        lineage: lineages[index],
      })),
    };
  },
});

/** Sets `a` on every unlocked row the run reads: a device that holds fewer rows writes fewer. */
export const sweep = embedded.replicated.mutation({
  args: { value: v.number() },
  handler: async (ctx, { value }) => {
    for (const row of await ctx.db.query("notes").collect()) {
      if (!row.locked) await ctx.db.patch(row._id, { a: value });
    }
    return null;
  },
});

export const remove = mutationGeneric({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => await ctx.db.delete(id),
});

/** A deployment job: locks or unlocks a row, or sets a field whatever the row holds. */
export const job = mutationGeneric({
  args: {
    id: v.id("notes"),
    locked: v.optional(v.boolean()),
    field: v.optional(v.union(v.literal("a"), v.literal("b"))),
    value: v.optional(v.number()),
  },
  handler: async (ctx, { id, locked, field, value }) => {
    if (locked !== undefined) await ctx.db.patch(id, { locked });
    if (field !== undefined && value !== undefined) {
      await ctx.db.patch(id, field === "a" ? { a: value } : { b: value });
    }
  },
});

export const seed = mutationGeneric({
  args: {},
  handler: async (ctx) => await ctx.db.insert("notes", { a: 0, b: 0, locked: false }),
});

export const read = mutationGeneric({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }): Promise<Note | null> => {
    const row = await ctx.db.get(id);
    return row === null ? null : { a: row.a, b: row.b, locked: row.locked };
  },
});

export const { push } = embedded;
export const { list } = embedded.revisions("notes");

/** The notes app under convex-test with the embedded component beside it. */
export class Notes {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./notes.ts": () => import("./notes"),
    },
  });

  constructor() {
    this.convex.registerComponent("embedded", componentSchema, {
      "./_generated/api.ts": () => import("../../src/component/_generated/api"),
      "./protocol.ts": () => import("../../src/component/protocol"),
      "./rows.ts": () => import("../../src/component/rows"),
      "./rev.ts": () => import("../../src/component/rev"),
    });
  }

  as(user: string) {
    return this.convex.withIdentity({ subject: user, tokenIdentifier: `token|${user}` });
  }

  async run<T>(name: string, args: Record<string, unknown>, user?: string): Promise<T> {
    const target = user === undefined ? this.convex : this.as(user);
    return (await target.mutation(makeFunctionReference<"mutation">(name), args)) as T;
  }

  async query<T>(name: string, args: Record<string, unknown>, user: string): Promise<T> {
    return (await this.as(user).query(makeFunctionReference<"query">(name), args)) as T;
  }
}

export type NoteRow = Note;
