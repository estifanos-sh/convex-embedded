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
 * An app whose rows hold a document of a list and a tree, saved and restored through the
 * embedded revisions API, each call a hosted mutation as a deployment runs it.
 */
export const schema = defineEmbeddedSchema({
  outlines: replicatedTable({
    plan: e.doc(
      v.object({
        items: v.optional(e.list(v.object({ label: v.string() }))),
        nodes: v.optional(e.tree(v.object({ label: v.string() }))),
      }),
    ),
  }),
});

const hosted = defineSchema(schema.tables);
const embedded = defineEmbedded({ component: component(componentsGeneric()["embedded"]), schema });
const { mutation } = embedded.replicated;
const revisions = embedded.revisions("outlines");

export const create = mutation({
  args: {},
  handler: async (ctx) => await ctx.db.insert("outlines", { plan: {} }),
});

export const write = mutation({
  args: { id: v.id("outlines"), plan: v.any() },
  handler: async (ctx, { id, plan }) => {
    await ctx.db.patch(id, { plan });
    return null;
  },
});

export const get = mutation({
  args: { id: v.id("outlines") },
  handler: async (ctx, { id }) => (await ctx.db.get(id))?.plan ?? null,
});

export const save = revisions.create;
export const restore = revisions.restore;
export const revision = revisions.get;

/** The app as a deployment runs it. */
export class Outline {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./outline.ts": () => import("./outline"),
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

  async query<T>(name: string, args: Record<string, unknown>): Promise<T> {
    return forged<T>(
      await this.convex.query(makeFunctionReference<"query">(`outline:${name}`), args),
    );
  }

  async mutation<T>(name: string, args: Record<string, unknown>): Promise<T> {
    return forged<T>(
      await this.convex.mutation(makeFunctionReference<"mutation">(`outline:${name}`), args),
    );
  }
}
