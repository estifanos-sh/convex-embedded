import {
  componentsGeneric,
  defineSchema,
  makeFunctionReference,
  paginationOptsValidator,
  queryGeneric,
  type GenericMutationCtx,
  type GenericDataModel,
} from "convex/server";
import { ConvexError, v } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import componentSchema from "../../src/component/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { defineEmbedded } from "../../src/server/define";
import { referencePath } from "../../src/server/hosted";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import type { Cost } from "./hosted";
import { child, component } from "./component";

/**
 * A tenant app as the row-sync design writes it: teams whose members read their issues through
 * an authorized, paginated query, and users who follow issues across teams.
 */
export const schema = defineEmbeddedSchema({
  members: replicatedTable({ team: v.string(), user: v.string() }).index("by_team_and_user", [
    "team",
    "user",
  ]),
  issues: replicatedTable({ team: v.string(), title: v.string() }).index("by_team", ["team"]),
  follows: replicatedTable({ user: v.string(), issue: v.id("issues") }).index("by_user", ["user"]),
});

const hosted = defineSchema(schema.tables);
const references = componentsGeneric();
const embedded = defineEmbedded({ component: component(references["embedded"]), schema });
const { replicated } = embedded;

export const issues = replicated.query({
  args: { team: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { team, paginationOpts }) => {
    const user = (await ctx.auth.getUserIdentity())?.subject ?? "";
    const member = await ctx.db
      .query("members")
      .withIndex("by_team_and_user", (q) => q.eq("team", team).eq("user", user))
      .unique();
    if (member === null) throw new ConvexError("not a member");
    return await ctx.db
      .query("issues")
      .withIndex("by_team", (q) => q.eq("team", team))
      .paginate(paginationOpts);
  },
});

export const followed = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const user = (await ctx.auth.getUserIdentity())?.subject ?? "";
    const page = await ctx.db
      .query("follows")
      .withIndex("by_user", (q) => q.eq("user", user))
      .paginate(paginationOpts);
    const followedIssues = await Promise.all(page.page.map((follow) => ctx.db.get(follow.issue)));
    return { ...page, page: followedIssues.filter((issue) => issue !== null) };
  },
});

export const { page } = embedded;

/** What a test reads of the component's page tables, which no application function exposes. */
const inspect = {
  holders: queryGeneric({
    args: { pageId: v.string() },
    handler: async (ctx, { pageId }) =>
      await ctx.db
        .query("holders")
        .withIndex("by_pageid", (q) => q.eq("pageId", pageId))
        .collect(),
  }),
  pages: queryGeneric({
    args: { replicaId: v.string() },
    handler: async (ctx, { replicaId }) =>
      await ctx.db
        .query("pages")
        .withIndex("by_replicaid_and_dirty", (q) => q.eq("replicaId", replicaId))
        .collect(),
  }),
  shapes: queryGeneric({
    args: {},
    handler: async (ctx) => await ctx.db.query("shapes").collect(),
  }),
};

export const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

export const REPLICA = "0123456789abcdef0123456789abcdef";

/** The app under convex-test with the embedded component registered beside it. */
export class App {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./app.ts": () => import("./app"),
    },
    transactionLimits: true,
  });
  readonly installation = referencePath(embedded.component.protocol.pull) ?? "";

  constructor() {
    this.convex.registerComponent("embedded", componentSchema, {
      "./_generated/api.ts": () => import("../../src/component/_generated/api"),
      "./protocol.ts": () => import("../../src/component/protocol"),
      "./rows.ts": () => import("../../src/component/rows"),
      "./inspect.ts": async () => inspect,
    });
  }

  as(user: string) {
    return this.convex.withIdentity({ subject: user, tokenIdentifier: `token|${user}` });
  }

  /** The query's result and reads as the page endpoint's capture transport answers them. */
  async capture(user: string, name: string, args: Record<string, unknown>) {
    const answered: unknown = await this.as(user).query(makeFunctionReference<"query">(name), {
      ...args,
      embeddedTransport: {
        kind: "capture",
        installation: this.installation,
        stack: [],
        topLevel: true,
      },
    });
    const result = answered as {
      embeddedResult: "eligible";
      result: { page: unknown[]; continueCursor: string; isDone: boolean };
      rows: Array<{ table: string; rowId: string }>;
      reads: Array<{
        topic: ArrayBuffer;
        lo: ArrayBuffer;
        hi: ArrayBuffer;
        shape?: unknown;
        page?: { edge: ArrayBuffer | null };
      }>;
    };
    if (result.embeddedResult !== "eligible") throw new Error("capture was refused");
    return result;
  }

  /** One page request under `user`, with what its transaction read and wrote. */
  async page(user: string, request: Record<string, unknown>) {
    return await this.as(user).run(async (ctx) => {
      const answered = await ctx.runMutation(makeFunctionReference<"mutation">("app:page"), {
        request: { replicaId: REPLICA, epoch: 0, runtime, ...request },
      });
      return { answered: answered as { pages: PageResult[] }, cost: await measured(ctx) };
    });
  }

  async inspect<T>(name: "holders" | "pages" | "shapes", args: Record<string, unknown>) {
    return await this.convex.run(
      async (ctx) => (await ctx.runQuery(child<"query">(`inspect/${name}`), args)) as T,
    );
  }

  async seed(write: (ctx: GenericMutationCtx<GenericDataModel>) => Promise<void>) {
    await this.convex.run(write);
  }
}

export type PageResult = {
  pageId: string;
  pending?: true;
  closed?: true;
  members: Array<{ table: string; rowId: string }>;
  changes: Array<{ op: string; table: string; rowId: string }>;
  removed: Array<{ table: string; rowId: string }>;
  resultRows: unknown[];
  continueCursor: string | null;
};

async function measured(ctx: GenericMutationCtx<GenericDataModel>): Promise<Cost> {
  const used = await ctx.meta.getTransactionMetrics();
  return {
    queries: used.databaseQueries.used,
    documentsRead: used.documentsRead.used,
    bytesRead: used.bytesRead.used,
    documentsWritten: used.documentsWritten.used,
    bytesWritten: used.bytesWritten.used,
  };
}
