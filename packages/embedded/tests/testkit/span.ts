import { componentsGeneric, defineSchema, makeFunctionReference } from "convex/server";
import { v, type GenericId } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import componentSchema from "../../src/component/schema";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { component } from "./component";
import { forged } from "./value";

/**
 * An app that saves a document with its blocks, under convex-test with the component: a revision
 * of the document row and each block's values beside it, written in one mutation and put back by
 * another. A hosted insert cannot author a collaborative field's first state, so the rows are
 * plain; collaborative fields restore through a revision's snapshots as any savepoint's do.
 */
export const schema = defineEmbeddedSchema({
  documents: replicatedTable({ order: v.array(v.id("blocks")) }),
  blocks: replicatedTable({ doc: v.id("documents"), text: v.string() }).index("by_doc", ["doc"]),
  savedBlocks: replicatedTable({
    revId: v.string(),
    block: v.id("blocks"),
    doc: v.id("documents"),
    text: v.string(),
  }).index("by_revId", ["revId"]),
});

const hosted = defineSchema(schema.tables);
const { rev } = component(componentsGeneric()["embedded"]);
const embedded = defineEmbedded({ component: component(componentsGeneric()["embedded"]), schema });
const { mutation, query } = embedded.replicated;

export const create = mutation({
  args: {},
  handler: async (ctx) => await ctx.db.insert("documents", { order: [] }),
});

export const add = mutation({
  args: { id: v.id("documents"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    const block = await ctx.db.insert("blocks", { doc: id, text });
    await ctx.db.patch(id, { order: [...document.order, block] });
    return block;
  },
});

/** Adds `count` blocks to a document in one mutation. */
export const fill = mutation({
  args: { id: v.id("documents"), count: v.number() },
  handler: async (ctx, { id, count }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    const order = [...document.order];
    for (let index = 0; index < count; index += 1)
      order.push(await ctx.db.insert("blocks", { doc: id, text: `block ${index}` }));
    await ctx.db.patch(id, { order });
    return null;
  },
});

export const edit = mutation({
  args: { block: v.id("blocks"), text: v.string() },
  handler: async (ctx, { block, text }) => {
    await ctx.db.patch(block, { text });
    return null;
  },
});

export const reverse = mutation({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    await ctx.db.patch(id, { order: document.order.toReversed() });
    return null;
  },
});

export const get = query({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get(id);
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_doc", (q) => q.eq("doc", id))
      .collect();
    return {
      order: document?.order ?? [],
      texts: Object.fromEntries(blocks.map((block) => [block._id, block.text])),
    };
  },
});

export const save = mutation({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    const { _id, _creationTime, ...value } = document;
    const { revId } = await ctx.runMutation(rev.create, {
      table: "documents",
      rowId: id,
      value,
      deleted: false,
    });
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_doc", (q) => q.eq("doc", id))
      .collect();
    for (const block of blocks)
      await ctx.db.insert("savedBlocks", { revId, block: block._id, doc: id, text: block.text });
    return { revId };
  },
});

export const restore = mutation({
  args: { id: v.id("documents"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    const revision = await ctx.runMutation(rev.restore, { table: "documents", rowId: id, revId });
    await ctx.db.replace(id, {
      order: forged<{ order: GenericId<"blocks">[] }>(revision.value).order,
    });
    const saved = await ctx.db
      .query("savedBlocks")
      .withIndex("by_revId", (q) => q.eq("revId", revId))
      .collect();
    const kept = new Set<string>();
    for (const { block, doc, text } of saved) {
      kept.add(block);
      if ((await ctx.db.get(block)) !== null) await ctx.db.replace(block, { doc, text });
    }
    const blocks = await ctx.db
      .query("blocks")
      .withIndex("by_doc", (q) => q.eq("doc", id))
      .collect();
    for (const block of blocks) if (!kept.has(block._id)) await ctx.db.delete(block._id);
    return null;
  },
});

/** The app as a deployment runs it: each call a hosted mutation or query no device ran. */
export class Span {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./span.ts": () => import("./span"),
    },
    transactionLimits: true,
  });

  constructor() {
    this.convex.registerComponent("embedded", componentSchema, {
      "./_generated/api.ts": () => import("../../src/component/_generated/api"),
      "./protocol.ts": () => import("../../src/component/protocol"),
      "./rows.ts": () => import("../../src/component/rows"),
      "./rev.ts": () => import("../../src/component/rev"),
    });
  }

  async mutation<T>(name: string, args: Record<string, unknown>): Promise<T> {
    return forged<T>(
      await this.convex.mutation(makeFunctionReference<"mutation">(`span:${name}`), args),
    );
  }

  /** One mutation's result and the documents and bytes its transaction read and wrote. */
  async measure<T>(name: string, args: Record<string, unknown>) {
    return await this.convex.run(async (ctx) => {
      const result = forged<T>(
        await ctx.runMutation(makeFunctionReference<"mutation">(`span:${name}`), args),
      );
      const used = await ctx.meta.getTransactionMetrics();
      return {
        result,
        cost: {
          documentsRead: used.documentsRead.used,
          bytesRead: used.bytesRead.used,
          documentsWritten: used.documentsWritten.used,
          bytesWritten: used.bytesWritten.used,
        },
      };
    });
  }

  async query<T>(name: string, args: Record<string, unknown>): Promise<T> {
    return forged<T>(await this.convex.query(makeFunctionReference<"query">(`span:${name}`), args));
  }
}
