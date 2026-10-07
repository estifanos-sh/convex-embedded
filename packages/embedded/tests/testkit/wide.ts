import { componentsGeneric, defineSchema, makeFunctionReference } from "convex/server";
import { v, type GenericId } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import componentSchema from "../../src/component/schema";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { child, component } from "./component";
import { forged } from "./value";

/** The collaborative fields a row of `rows` declares: past what one materialization reads. */
export const FIELDS = 200;

const names = Array.from({ length: FIELDS }, (_, at) => `f${at}`);

export const schema = defineEmbeddedSchema({
  rows: replicatedTable(Object.fromEntries(names.map((name) => [name, e.count()]))),
  kinds: replicatedTable({
    count: e.count(),
    text: e.text(),
    set: e.set(v.string()),
    rich: e.text({ marks: true }),
    doc: e.doc(v.any()),
  }),
});

const hosted = defineSchema(schema.tables);
const embedded = defineEmbedded({ component: component(componentsGeneric()["embedded"]), schema });

export const create = embedded.replicated.mutation({
  args: {},
  handler: async (ctx) =>
    await ctx.db.insert("rows", Object.fromEntries(names.map((name) => [name, 0]))),
});

/** Adds one to each of the first `count` fields of the row. */
export const bump = embedded.replicated.mutation({
  args: { id: v.id("rows"), count: v.number() },
  handler: async (ctx, { id, count }) => {
    await ctx.db.patch(id, Object.fromEntries(names.slice(0, count).map((name) => [name, 1])));
    return null;
  },
});

/** Inserts a row of every collaborative kind holding `values`. */
export const kinds = embedded.replicated.mutation({
  args: { values: v.any() },
  handler: async (ctx, { values }) => await ctx.db.insert("kinds", values),
});

export const remove = embedded.replicated.mutation({
  args: { id: v.id("rows") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});

/** A row of many collaborative fields, under convex-test with the component. */
export class Wide {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./wide.ts": () => import("./wide"),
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
      await this.convex.mutation(makeFunctionReference<"mutation">(`wide:${name}`), args),
    );
  }

  /** The row as the app keeps it, its fields' copies included. */
  async row(id: string): Promise<Record<string, unknown> | null> {
    return await this.convex.run(async (ctx) => await ctx.db.get(forged<GenericId<"rows">>(id)));
  }

  /** A row of the `kinds` table as the app keeps it. */
  async kinds(id: string): Promise<Record<string, unknown> | null> {
    return await this.convex.run(async (ctx) => await ctx.db.get(forged<GenericId<"kinds">>(id)));
  }

  /** Every field of the row as the component renders it, read in one call per field. */
  async rendered(id: string, field: string): Promise<unknown> {
    const [read] = forged<{ values: Record<string, unknown> }[]>(
      await this.convex.run(
        async (ctx) =>
          await ctx.runQuery(child<"query">("protocol/materialize"), {
            rows: [{ table: "rows", rowId: id, fields: [field] }],
          }),
      ),
    );
    return read?.values[field];
  }
}
