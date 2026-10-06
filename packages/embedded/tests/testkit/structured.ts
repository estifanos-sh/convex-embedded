import {
  componentsGeneric,
  defineSchema,
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { v, type GenericId } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import { internalMutation } from "../../src/component/_generated/server";
import { Fields } from "../../src/component/merge/field";
import componentSchema from "../../src/component/schema";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import type { Cost } from "./hosted";
import { child, component } from "./component";
import { forged } from "./value";

/**
 * A structured document as the demo holds one, under convex-test with the component: blocks are
 * rows with their own rich text, ordered by a list of their ids on the document, each edit one
 * hosted mutation that writes with a plain `patch`, `insert` or `delete`.
 */
export const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    title: v.optional(e.text()),
    body: v.optional(e.doc(v.object({ blocks: v.optional(e.list(v.id("blocks"))) }))),
  }),
  blocks: replicatedTable({
    documentId: v.id("documents"),
    content: v.optional(e.text()),
  }).index("by_documentId", ["documentId"]),
});

const hosted = defineSchema(schema.tables);
const embedded = defineEmbedded({ component: component(componentsGeneric()["embedded"]), schema });
const { mutation } = embedded.replicated;

/**
 * The ids one write adds to the order, under a group's 256 commands: a divisor of every document
 * size measured, so each ends on an append of the same size, whose group row an edit reads back.
 */
const FILL = 100;

type Block = GenericId<"blocks">;

export const create = mutation({
  args: {},
  handler: async (ctx) => await ctx.db.insert("documents", {}),
});

/** Inserts `count` blocks of the document; their text and their place in its order come later. */
export const insert = mutation({
  args: { id: v.id("documents"), count: v.number() },
  handler: async (ctx, { id, count }) => {
    const blocks: Block[] = [];
    for (let index = 0; index < count; index += 1)
      blocks.push(await ctx.db.insert("blocks", { documentId: id }));
    return blocks;
  },
});

/** Appends `blocks` to the document's order. */
export const append = mutation({
  args: { id: v.id("documents"), blocks: v.array(v.id("blocks")) },
  handler: async (ctx, { id, blocks }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    await ctx.db.patch(id, { body: { blocks: [...(document.body?.blocks ?? []), ...blocks] } });
    return null;
  },
});

/**
 * Names each block by an id a replica minted, as a replay's insert records it: the order's groups
 * then hold those lineage ids, which every read maps back to the hosted rows.
 */
export const adopt = mutationGeneric({
  args: { blocks: v.array(v.string()), lineages: v.array(v.string()) },
  handler: async (ctx, { blocks, lineages }) => {
    await ctx.runMutation(child<"mutation">("inspect/adopt"), {
      rows: blocks.map((rowId, index) => ({ rowId, lineage: lineages[index] ?? "" })),
    });
    return null;
  },
});

/** The id a replica minting under `prefix` gives its `counter`th row. */
export function minted(prefix: string, counter: number): string {
  return `blocks|${prefix}${counter.toString(16).padStart(16, "0")}`;
}

/** Writes a block's first text: a hosted insert leaves its collaborative fields to later writes. */
export const write = mutation({
  args: { block: v.id("blocks"), text: v.string() },
  handler: async (ctx, { block, text }) => {
    await ctx.db.patch(block, { content: text });
    return null;
  },
});

export const type = mutation({
  args: { block: v.id("blocks"), index: v.number(), text: v.string() },
  handler: async (ctx, { block, index, text }) => {
    const row = await ctx.db.get(block);
    if (row === null) throw new Error("missing");
    const scalars = Array.from(row.content ?? "");
    scalars.splice(index, 0, ...Array.from(text));
    await ctx.db.patch(block, { content: scalars.join("") });
    return null;
  },
});

/** Moves `block` to just after `after` in the document's order. */
export const move = mutation({
  args: { id: v.id("documents"), block: v.id("blocks"), after: v.id("blocks") },
  handler: async (ctx, { id, block, after }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    const order = (document.body?.blocks ?? []).filter((held: Block) => held !== block);
    order.splice(order.indexOf(after) + 1, 0, block);
    await ctx.db.patch(id, { body: { blocks: order } });
    return null;
  },
});

/**
 * Splits `block` at `at`: it keeps the text before, and a new block right after it takes the
 * rest with the next write, since a hosted insert leaves its collaborative fields to later ones.
 */
export const split = mutation({
  args: { id: v.id("documents"), block: v.id("blocks"), at: v.number() },
  handler: async (ctx, { id, block, at }) => {
    const [document, row] = [await ctx.db.get(id), await ctx.db.get(block)];
    if (document === null || row === null) throw new Error("missing");
    await ctx.db.patch(block, {
      content: Array.from(row.content ?? "")
        .slice(0, at)
        .join(""),
    });
    const next = await ctx.db.insert("blocks", { documentId: id });
    const order = [...(document.body?.blocks ?? [])];
    order.splice(order.indexOf(block) + 1, 0, next);
    await ctx.db.patch(id, { body: { blocks: order } });
    return next;
  },
});

/** Merges `next` into `block`: its text appended, its row deleted, its id out of the order. */
export const merge = mutation({
  args: { id: v.id("documents"), block: v.id("blocks"), next: v.id("blocks") },
  handler: async (ctx, { id, block, next }) => {
    const [document, row, following] = [
      await ctx.db.get(id),
      await ctx.db.get(block),
      await ctx.db.get(next),
    ];
    if (document === null || row === null || following === null) throw new Error("missing");
    await ctx.db.patch(block, { content: (row.content ?? "") + (following.content ?? "") });
    await ctx.db.delete(next);
    await ctx.db.patch(id, {
      body: { blocks: (document.body?.blocks ?? []).filter((held: Block) => held !== next) },
    });
    return null;
  },
});

export const retitle = mutation({
  args: { id: v.id("documents"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    await ctx.db.patch(id, { title: (document.title ?? "") + text });
    return null;
  },
});

/** The document's order, as a deployment reads it. */
export const order = embedded.replicated.query({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => (await ctx.db.get(id))?.body?.blocks ?? [],
});

/** The document's body as its row keeps it, and as the component renders the field. */
export const copies = queryGeneric({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    const [read] = forged<{ values: Record<string, unknown> }[]>(
      await ctx.runQuery(child<"query">("protocol/materialize"), {
        rows: [{ table: "documents", rowId: id, fields: ["body"] }],
      }),
    );
    return { kept: row?.["body"], rendered: read?.values["body"] };
  },
});

/** The component's insertion rows, written as a replay records a replica's insert. */
const inspect = {
  adopt: internalMutation({
    args: { rows: v.array(v.object({ rowId: v.string(), lineage: v.string() })) },
    handler: async (ctx, { rows }) => {
      const fields = new Fields(ctx);
      for (const [ordinal, { rowId, lineage }] of rows.entries())
        await fields.insert({ table: "blocks", id: rowId, ordinal }, "adopted", lineage);
    },
  }),
};

/** The structured app as a deployment runs it: each edit a hosted mutation no device ran. */
export class Structured {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./structured.ts": () => import("./structured"),
    },
    transactionLimits: true,
  });

  constructor() {
    this.convex.registerComponent("embedded", componentSchema, {
      "./_generated/api.ts": () => import("../../src/component/_generated/api"),
      "./protocol.ts": () => import("../../src/component/protocol"),
      "./rows.ts": () => import("../../src/component/rows"),
      "./rev.ts": () => import("../../src/component/rev"),
      "./inspect.ts": async () => inspect,
    });
  }

  async mutation<T>(name: string, args: Record<string, unknown>): Promise<T> {
    return forged<T>(
      await this.convex.mutation(makeFunctionReference<"mutation">(`structured:${name}`), args),
    );
  }

  async query<T>(name: string, args: Record<string, unknown>): Promise<T> {
    return forged<T>(
      await this.convex.query(makeFunctionReference<"query">(`structured:${name}`), args),
    );
  }

  /**
   * A document of `blocks` blocks, each with its text; `offline` names them by ids a replica
   * minted, as blocks two replicas wrote offline are named.
   */
  async document(blocks: number, offline: boolean): Promise<string> {
    const id = await this.mutation<string>("create", {});
    for (let from = 0; from < blocks; from += FILL) {
      const inserted = await this.mutation<string[]>("insert", {
        id,
        count: Math.min(FILL, blocks - from),
      });
      for (const [at, block] of inserted.entries())
        await this.mutation("write", { block, text: `block ${from + at}` });
      if (offline)
        await this.mutation("adopt", {
          blocks: inserted,
          lineages: inserted.map((_, at) =>
            minted(((from / FILL) % 2).toString(16).repeat(16), from + at),
          ),
        });
      await this.mutation("append", { id, blocks: inserted });
    }
    await this.settle();
    return id;
  }

  /** Runs every fold and collection the writes so far scheduled, as a deployment does. */
  async settle(): Promise<void> {
    await this.convex.finishAllScheduledFunctions(() => undefined);
  }

  /** One mutation and the queries, documents and bytes its transaction read and wrote. */
  async measure(name: string, args: Record<string, unknown>): Promise<Cost> {
    return await this.convex.run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">(`structured:${name}`), args);
      const used = await ctx.meta.getTransactionMetrics();
      return {
        queries: used.databaseQueries.used,
        documentsRead: used.documentsRead.used,
        bytesRead: used.bytesRead.used,
        documentsWritten: used.documentsWritten.used,
        bytesWritten: used.bytesWritten.used,
      };
    });
  }
}
