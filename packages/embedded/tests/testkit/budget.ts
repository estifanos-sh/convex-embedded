import {
  componentsGeneric,
  defineSchema,
  type GenericDataModel,
  type GenericMutationCtx,
  makeFunctionReference,
  mutationGeneric,
} from "convex/server";
import { ConvexError, v } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import componentSchema from "../../src/component/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component } from "./component";
import { forged } from "./value";

/** Rows a replicated mutation writes and reads, each carrying a drawn pad. */
export const schema = defineEmbeddedSchema({
  items: replicatedTable({ pad: v.string() }),
  notes: replicatedTable({ body: e.text() }),
});

const hosted = defineSchema(schema.tables);
const embedded = defineEmbedded({ component: component(componentsGeneric()["embedded"]), schema });

/** Inserts `count` rows of a `pad` byte string each. */
export const fill = embedded.replicated.mutation({
  args: { count: v.number(), pad: v.number() },
  handler: async (ctx, { count, pad }) => {
    for (let at = 0; at < count; at += 1) await ctx.db.insert("items", { pad: "p".repeat(pad) });
    return null;
  },
});

/** Reads every row, `lookups` more times each by id, and writes one row. */
export const scan = embedded.replicated.mutation({
  args: { lookups: v.number() },
  handler: async (ctx, { lookups }) => {
    const rows = await ctx.db.query("items").collect();
    for (let at = 0; at < lookups; at += 1) {
      const row = rows[at % Math.max(1, rows.length)];
      if (row !== undefined) await ctx.db.get(row._id);
    }
    await ctx.db.insert("items", { pad: "" });
    return rows.length;
  },
});

/** Inserts `count` notes, each with an empty text. */
export const notes = embedded.replicated.mutation({
  args: { count: v.number() },
  handler: async (ctx, { count }) => {
    for (let at = 0; at < count; at += 1) await ctx.db.insert("notes", { body: "" });
    return null;
  },
});

/** Writes `text` over the body of every note: one write each, which the engine authors after. */
export const write = embedded.replicated.mutation({
  args: { text: v.string() },
  handler: async (ctx, { text }) => {
    for (const note of await ctx.db.query("notes").collect())
      await ctx.db.patch(note._id, { body: text });
    return null;
  },
});

/** Deletes every note. */
export const drop = embedded.replicated.mutation({
  args: {},
  handler: async (ctx) => {
    for (const note of await ctx.db.query("notes").collect()) await ctx.db.delete(note._id);
    return null;
  },
});

/** Every row, read whole by a replicated query. */
export const count = embedded.replicated.query({
  args: {},
  handler: async (ctx) => (await ctx.db.query("items").collect()).length,
});

/** Refuses whatever it is asked: a replay that settles rejected at once. */
export const refuse = embedded.replicated.mutation({
  args: {},
  handler: async () => {
    throw new ConvexError("refused by the application");
  },
});

/** Rows written outside any replay, one bounded batch at a time. */
export const seed = mutationGeneric({
  args: { count: v.number(), pad: v.number() },
  handler: async (ctx, { count, pad }) => {
    for (let at = 0; at < count; at += 1) await ctx.db.insert("items", { pad: "p".repeat(pad) });
    return null;
  },
});

export const { push } = embedded;

const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

/** The limits a test lowers Convex's to, so a drawn workload crosses each quickly. */
export type Limits = {
  documentsRead: number;
  bytesRead: number;
  databaseQueries: number;
  documentsWritten: number;
  bytesWritten: number;
};

/** The app under convex-test with Convex's transaction limits lowered to `limits`. */
export class Budgeted {
  readonly convex: TestConvex<typeof hosted>;
  #sequence = 0n;

  constructor(readonly limits: Limits) {
    this.convex = convexTest({
      schema: hosted,
      modules: {
        "./_generated/api.ts": async () => ({}),
        "./budget.ts": () => import("./budget"),
      },
      transactionLimits: limits,
    });
    this.convex.registerComponent("embedded", componentSchema, {
      "./_generated/api.ts": () => import("../../src/component/_generated/api"),
      "./protocol.ts": () => import("../../src/component/protocol"),
      "./rows.ts": () => import("../../src/component/rows"),
      "./rev.ts": () => import("../../src/component/rev"),
    });
  }

  /** Writes `count` rows of `pad` bytes, a batch of `batch` per transaction. */
  async seed(count: number, pad: number, batch: number): Promise<void> {
    for (let from = 0; from < count; from += batch)
      await this.convex.mutation(makeFunctionReference<"mutation">("budget:seed"), {
        count: Math.min(batch, count - from),
        pad,
      });
  }

  /** The hosted mutation called directly, no device replaying it. */
  async call(
    name: "fill" | "scan" | "notes" | "write" | "drop",
    args: Record<string, unknown>,
  ): Promise<unknown> {
    return await this.convex.mutation(makeFunctionReference<"mutation">(`budget:${name}`), args);
  }

  /** A device's replay of `name` pushed, and the settlement the push answers. */
  async push(name: "fill" | "scan" | "refuse", args: Record<string, unknown>, again = false) {
    return (await this.measured(name, args, again)).settlement;
  }

  /** A push as `push` makes it, with what its whole transaction spent. */
  async measured(name: "fill" | "scan" | "refuse", args: Record<string, unknown>, again = false) {
    if (!again) this.#sequence += 1n;
    const sequence = this.#sequence;
    const mutationId = `mutation-${sequence}`;
    return await this.convex.run(async (ctx) => {
      const settlement = forged<{
        outcome: string;
        error?: { code: string; refusal?: string; reason?: string };
      }>(
        await ctx.runMutation(makeFunctionReference<"mutation">("budget:push"), {
          request: {
            kind: "mutation",
            functionName: `budget:${name}`,
            args,
            replicaId: "0123456789abcdef0123456789abcdef",
            commitSeq: sequence,
            consumedSeq: sequence - 1n,
            mutationId,
            replayId: mutationId,
            logicalFingerprint: mutationId,
            runtime,
            mutationTime: 1,
            randomSeed: "seed",
            inserts: [],
            reads: [],
            schedules: [],
            uploads: [],
            merge: [],
            revisionCheckpoints: [],
            afterImages: [],
          },
        }),
      );
      return { settlement, spent: await ctx.meta.getTransactionMetrics() };
    });
  }

  /** The replicated query reading every row, called as a client calls it. */
  async count(): Promise<number> {
    return forged<number>(
      await this.convex.query(makeFunctionReference<"query">("budget:count"), {}),
    );
  }

  /** Whether the component still reads the body of the notes `ids`, once they are gone. */
  async reads(ids: readonly string[]): Promise<boolean[]> {
    return await this.convex.run(
      async (ctx) => await Promise.all(ids.map((id) => this.#read(ctx, id))),
    );
  }

  async #read(ctx: GenericMutationCtx<GenericDataModel>, id: string): Promise<boolean> {
    const read = forged<{ kind?: string }>(
      await ctx.runQuery(componentsGeneric()["embedded"].protocol.causalRead, {
        table: "notes",
        rowId: id,
        field: "body",
        cursor: null,
      }),
    );
    return read.kind !== "stale";
  }

  /** The ids of the notes the deployment holds. */
  async ids(): Promise<string[]> {
    return await this.convex.run(async (ctx) =>
      (await ctx.db.query("notes").collect()).map((note) => note._id),
    );
  }

  /** Every note's body as the deployment's row holds it. */
  async bodies(): Promise<unknown[]> {
    return await this.convex.run(async (ctx) =>
      (await ctx.db.query("notes").collect()).map((note) => forged<{ body?: unknown }>(note).body),
    );
  }

  /** The rows the deployment holds. */
  async rows(): Promise<number> {
    return await this.convex.run(async (ctx) => (await ctx.db.query("items").collect()).length);
  }
}
