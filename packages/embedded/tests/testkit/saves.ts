import { componentsGeneric, defineSchema, makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import componentSchema from "../../src/component/schema";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component } from "./component";
import { forged } from "./value";

/**
 * An app that saves a row of collaborative fields as a revision and restores it by patching the
 * revision's value back, each a hosted mutation: a document of a list, a tree and a rich text, and
 * eight plain texts.
 */
const texts = Object.fromEntries(
  Array.from({ length: 8 }, (_, at) => [`t${at}`, v.optional(e.text())]),
);

export const schema = defineEmbeddedSchema({
  docs: replicatedTable({
    plan: e.doc(
      v.object({
        items: v.optional(e.list(v.object({ label: v.string() }))),
        nodes: v.optional(e.tree(v.object({ label: v.string() }))),
        content: v.optional(e.text({ marks: true })),
      }),
    ),
    ...texts,
  }),
});

const hosted = defineSchema(schema.tables);
const { rev } = component(componentsGeneric()["embedded"]);
const embedded = defineEmbedded({ component: component(componentsGeneric()["embedded"]), schema });
const { mutation } = embedded.replicated;

export const create = mutation({
  args: {},
  handler: async (ctx) => await ctx.db.insert("docs", { plan: {} }),
});

export const write = mutation({
  args: { id: v.id("docs"), value: v.any() },
  handler: async (ctx, { id, value }) => {
    await ctx.db.patch(id, value);
    return null;
  },
});

export const get = mutation({
  args: { id: v.id("docs") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error("missing");
    const { _id, _creationTime, ...value } = row;
    return value;
  },
});

export const save = mutation({
  args: { id: v.id("docs") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new Error("missing");
    const { _id, _creationTime, ...value } = row;
    return await ctx.runMutation(rev.create, { table: "docs", rowId: id, value, deleted: false });
  },
});

export const restore = mutation({
  args: { id: v.id("docs"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    const revision = await ctx.runMutation(rev.restore, { table: "docs", rowId: id, revId });
    await ctx.db.patch(id, forged<Record<string, unknown>>(revision.value));
    return null;
  },
});

/** The app as a deployment runs it: each call a hosted mutation no device ran. */
export class Saves {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./saves.ts": () => import("./saves"),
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
      await this.convex.mutation(makeFunctionReference<"mutation">(`saves:${name}`), args),
    );
  }

  /** One mutation's result and the documents and bytes its transaction read and wrote. */
  async measure<T>(name: string, args: Record<string, unknown>) {
    return await this.convex.run(async (ctx) => {
      const result = forged<T>(
        await ctx.runMutation(makeFunctionReference<"mutation">(`saves:${name}`), args),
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
}
