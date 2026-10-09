import {
  componentsGeneric,
  defineSchema,
  makeFunctionReference,
  mutationGeneric,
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
import { identityAttribute } from "../../src/server/replay";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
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
  /** Notes with a collaborative title, listed most recently updated first. */
  notes: replicatedTable({ updatedAt: v.number(), title: e.text() }).index("by_updatedAt", [
    "updatedAt",
  ]),
  /** Rows of eight collaborative fields of every standalone kind, listed in order. */
  wide: replicatedTable({
    at: v.number(),
    f0: e.text(),
    f1: e.count(),
    f2: e.set(v.string()),
    f3: e.doc(v.record(v.string(), v.any())),
    f4: e.text(),
    f5: e.count(),
    f6: e.set(v.string()),
    f7: e.doc(v.record(v.string(), v.any())),
  }).index("by_at", ["at"]),
});

const hosted = defineSchema(schema.tables);
const references = componentsGeneric();
const embeddedComponent = component(references["embedded"]);
const embedded = defineEmbedded({ component: embeddedComponent, schema });
const { replicated } = embedded;

export const issues = replicated.query({
  args: {
    team: v.string(),
    paginationOpts: paginationOptsValidator,
    order: v.optional(v.union(v.literal("asc"), v.literal("desc"))),
  },
  handler: async (ctx, { team, paginationOpts, order }) => {
    const user = (await ctx.auth.getUserIdentity())?.subject ?? "";
    const member = await ctx.db
      .query("members")
      .withIndex("by_team_and_user", (q) => q.eq("team", team).eq("user", user))
      .unique();
    if (member === null) throw new ConvexError("not a member");
    const page = await ctx.db
      .query("issues")
      .withIndex("by_team", (q) => q.eq("team", team))
      .order(order ?? "asc")
      .paginate(paginationOpts);
    if (page.page.some((issue) => issue.title === "refuse")) throw new ConvexError("refused");
    return page;
  },
});

const edge = v.optional(v.object({ team: v.string(), open: v.boolean() }));

/** The members a page at a time, in either order, between drawn bounds on their team. */
export const ranked = replicated.query({
  args: {
    paginationOpts: paginationOptsValidator,
    order: v.union(v.literal("asc"), v.literal("desc")),
    lower: edge,
    upper: edge,
  },
  handler: async (ctx, { paginationOpts, order, lower, upper }) => {
    const page = await ctx.db
      .query("members")
      .withIndex("by_team_and_user", (q) => {
        const from =
          lower === undefined
            ? q
            : lower.open
              ? q.gt("team", lower.team)
              : q.gte("team", lower.team);
        if (upper === undefined) return from;
        return upper.open ? from.lt("team", upper.team) : from.lte("team", upper.team);
      })
      .order(order)
      .paginate(paginationOpts);
    return { ...page, page: page.page.map(({ _id }) => ({ _id })) };
  },
});

/** One user's memberships a page at a time, read by filtering every member. */
export const enrolled = replicated.query({
  args: { paginationOpts: paginationOptsValidator, user: v.string() },
  handler: async (ctx, { paginationOpts, user }) => {
    const page = await ctx.db
      .query("members")
      .withIndex("by_team_and_user")
      .filter((q) => q.eq(q.field("user"), user))
      .paginate(paginationOpts);
    return { ...page, page: page.page.map(({ _id }) => ({ _id })) };
  },
});

/** Enrolls `user` in `team`. */
export const enroll = replicated.mutation({
  args: { team: v.string(), user: v.string() },
  handler: async (ctx, member) => {
    await ctx.db.insert("members", member);
  },
});

/** A team's issues read whole, beside the paginated reads of the same prefix. */
export const everything = replicated.query({
  args: { team: v.string() },
  handler: async (ctx, { team }) => {
    const user = (await ctx.auth.getUserIdentity())?.subject ?? "";
    const member = await ctx.db
      .query("members")
      .withIndex("by_team_and_user", (q) => q.eq("team", team).eq("user", user))
      .unique();
    if (member === null) throw new ConvexError("not a member");
    return await ctx.db
      .query("issues")
      .withIndex("by_team", (q) => q.eq("team", team))
      .collect();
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

/** The writes the row-sync gates draw, each through the replicated builder so it reaches the fan. */
export const write = replicated.mutation({
  args: {
    op: v.union(
      v.literal("add"),
      v.literal("rename"),
      v.literal("move"),
      v.literal("remove"),
      v.literal("join"),
      v.literal("leave"),
    ),
    team: v.string(),
    user: v.string(),
    title: v.string(),
    id: v.optional(v.string()),
    count: v.optional(v.number()),
  },
  handler: async (ctx, { op, team, user, title, id, count }) => {
    const issue = id === undefined ? null : ctx.db.normalizeId("issues", id);
    if (op === "add") {
      for (let index = 0; index < (count ?? 1); index += 1) {
        await ctx.db.insert("issues", { team, title: `${title}-${index}` });
      }
    } else if (op === "rename" && issue !== null) await ctx.db.patch(issue, { title });
    else if (op === "move" && issue !== null) await ctx.db.patch(issue, { team });
    else if (op === "remove" && issue !== null) await ctx.db.delete(issue);
    else if (op === "join") await ctx.db.insert("members", { team, user });
    else if (op === "leave") {
      const member = await ctx.db
        .query("members")
        .withIndex("by_team_and_user", (q) => q.eq("team", team).eq("user", user))
        .first();
      if (member !== null) await ctx.db.delete(member._id);
    }
  },
});

/** The notes most recently updated first, a page at a time, each with its title. */
export const notes = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const result = await ctx.db
      .query("notes")
      .withIndex("by_updatedAt")
      .order("desc")
      .paginate(paginationOpts);
    return {
      ...result,
      page: result.page.map(({ _id, title, updatedAt }) => ({ _id, title, updatedAt })),
    };
  },
});

/** The notes a page at a time, newest first once the first wide row's count is past zero. */
export const ordered = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    const [first] = await ctx.db.query("wide").withIndex("by_at").take(1);
    const order = first !== undefined && first.f1 > 0 ? "desc" : "asc";
    const result = await ctx.db
      .query("notes")
      .withIndex("by_updatedAt")
      .order(order)
      .paginate(paginationOpts);
    return { ...result, page: result.page.map(({ _id }) => ({ _id })) };
  },
});

/** Inserts `count` notes from `updatedAt` up, their titles empty until an edit writes them. */
export const note = replicated.mutation({
  args: { updatedAt: v.number(), count: v.number() },
  handler: async (ctx, { updatedAt, count }) => {
    for (let index = 0; index < count; index += 1) {
      await ctx.db.insert("notes", { updatedAt: updatedAt + index, title: "" });
    }
  },
});

/** Appends `text` to a note's title, as a hosted edit does. */
export const retitle = replicated.mutation({
  args: { id: v.id("notes"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    const note = await ctx.db.get(id);
    if (note === null) return;
    await ctx.db.patch(id, { title: `${note.title}${text}` });
  },
});

/** The wide rows in order, a page at a time, each with the first `fields` of its fields. */
export const wide = replicated.query({
  args: { paginationOpts: paginationOptsValidator, fields: v.number() },
  handler: async (ctx, { paginationOpts, fields }) => {
    const result = await ctx.db.query("wide").withIndex("by_at").paginate(paginationOpts);
    const names = ["f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7"].slice(0, fields);
    return {
      ...result,
      page: result.page.map((row) =>
        Object.fromEntries([
          ["_id", row._id],
          ...names.map((name) => [name, row[name as keyof typeof row]]),
        ]),
      ),
    };
  },
});

/** Inserts `count` wide rows, every field empty. */
export const widen = replicated.mutation({
  args: { count: v.number() },
  handler: async (ctx, { count }) => {
    for (let index = 0; index < count; index += 1) {
      await ctx.db.insert("wide", {
        at: index,
        f0: "",
        f1: 0,
        f2: [],
        f3: {},
        f4: "",
        f5: 0,
        f6: [],
        f7: {},
      });
    }
  },
});

/** One edit of every field of a wide row, as a hosted edit makes it. */
export const touch = replicated.mutation({
  args: { id: v.id("wide"), edit: v.number() },
  handler: async (ctx, { id, edit }) => {
    const row = await ctx.db.get(id);
    if (row === null) return;
    await ctx.db.patch(id, {
      f0: `${row.f0}${edit % 10}`,
      f1: row.f1 + 1,
      f2: [...row.f2.filter((member) => member !== `m${edit - 2}`), `m${edit}`],
      f3: { ...row.f3, [`k${edit % 16}`]: edit },
      f4: `e${edit}`,
      f5: row.f5 - 1,
      f6: [`n${edit % 4}`],
      f7: { at: edit },
    });
  },
});

/** Writes a wide row back whole with `ctx.db.replace`, as a restore writes a revision's value. */
export const rewrite = replicated.mutation({
  args: { id: v.id("wide") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get(id);
    if (row === null) return;
    const { _id, _creationTime, ...value } = row;
    await ctx.db.replace(id, value);
  },
});

export const { page, pull } = embedded;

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
        .withIndex("by_replicaid_and_identity_and_epoch_and_dirty", (q) =>
          q.eq("replicaId", replicaId),
        )
        .collect(),
  }),
  shapes: queryGeneric({
    args: {},
    handler: async (ctx) => await ctx.db.query("shapes").collect(),
  }),
  jobs: queryGeneric({
    args: { recent: v.optional(v.number()), name: v.optional(v.string()) },
    handler: async (ctx, { recent, name }) =>
      (recent === undefined
        ? await ctx.db.system.query("_scheduled_functions").collect()
        : await ctx.db.system.query("_scheduled_functions").order("desc").take(recent)
      )
        .filter((job) => job.state.kind === "pending" && job.name === (name ?? "rows:fan"))
        .map((job) => ({
          id: job._id,
          name: job.name,
          args: job.args[0] as Record<string, unknown>,
        })),
  }),
  holdersOf: queryGeneric({
    args: { replicaId: v.string() },
    handler: async (ctx, { replicaId }) => {
      const pages = await ctx.db
        .query("pages")
        .withIndex("by_replicaid_and_identity_and_epoch_and_dirty", (q) =>
          q.eq("replicaId", replicaId),
        )
        .collect();
      let count = 0;
      for (const held of pages) {
        count += (
          await ctx.db
            .query("holders")
            .withIndex("by_pageid", (q) => q.eq("pageId", held._id))
            .collect()
        ).length;
      }
      return count;
    },
  }),
  /** Copies a page and its holders to `replicas` more replicas, numbered from `from`. */
  clone: mutationGeneric({
    args: { pageId: v.string(), from: v.number(), replicas: v.number() },
    handler: async (ctx, { pageId, from, replicas }) => {
      const page = await ctx.db.get("pages", pageId as never);
      if (page === null) throw new Error("no page");
      const held = await ctx.db
        .query("holders")
        .withIndex("by_pageid", (q) => q.eq("pageId", pageId))
        .collect();
      const { _id, _creationTime, ...fields } = page as Record<string, unknown>;
      for (let index = from; index < from + replicas; index += 1) {
        const replicaId = (index + 1).toString(16).padStart(32, "0");
        const copy = await ctx.db.insert("pages", { ...fields, replicaId } as never);
        for (const { _id: _holder, _creationTime: _at, ...holder } of held) {
          await ctx.db.insert("holders", { ...holder, replicaId, pageId: copy } as never);
        }
      }
    },
  }),
  /** Adds `count` pages to a replica that hold nothing a write can reach. */
  fill: mutationGeneric({
    args: { identity: v.string(), replicaId: v.string(), count: v.number(), dirty: v.boolean() },
    handler: async (ctx, { identity, replicaId, count, dirty }) => {
      for (let index = 0; index < count; index += 1) {
        await ctx.db.insert("pages", {
          identity,
          replicaId,
          epoch: 0,
          query: "app:issues",
          args: {},
          cursor: null,
          endCursor: null,
          members: [],
          dirty,
        } as never);
      }
    },
  }),
  cancel: mutationGeneric({
    args: { id: v.id("_scheduled_functions") },
    handler: async (ctx, { id }) => {
      await ctx.scheduler.cancel(id);
    },
  }),
};

export type Job = { id: string; name: string; args: Record<string, unknown> };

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
  readonly installation = referencePath(embeddedComponent.protocol.causalRead) ?? "";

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
      embeddedTransport: { installation: this.installation, stack: [] },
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
    const { answered, cost } = await this.answer(user, request);
    if (!("pages" in answered)) throw new Error(`the page request was answered ${answered.code}`);
    return { answered, cost };
  }

  /** One page request under `user`, answered as it is: its pages, or a rebase. */
  async answer(user: string, request: Record<string, unknown>) {
    return await this.as(user).run(async (ctx) => {
      const answered = await ctx.runMutation(makeFunctionReference<"mutation">("app:page"), {
        request: { replicaId: REPLICA, epoch: 0, runtime, ...request },
      });
      return {
        answered: answered as { pages: PageResult[] } | Rebase,
        cost: await measured(ctx),
      };
    });
  }

  /** A watching replica's open or re-run as `user` reads it at this moment, with its cost. */
  async read(user: string, request: Record<string, unknown>) {
    return await this.as(user).run(async (ctx) => {
      const answered = (await ctx.runQuery(makeFunctionReference<"query">("app:pull"), {
        request: { replicaId: REPLICA, epoch: 0, runtime, ...request },
      })) as Snapshot | Rebase;
      return { answered, cost: await measured(ctx) };
    });
  }

  /** The mutation that holds what `read` answered, with its cost. */
  async hold(user: string, read: Snapshot) {
    return await this.as(user).run(async (ctx) => {
      const answered = (await ctx.runMutation(makeFunctionReference<"mutation">("app:page"), {
        request: {
          kind: "hold",
          replicaId: read.registration.scope.replicaId,
          epoch: read.registration.scope.epoch,
          runtime,
          registration: read.registration,
        },
      })) as { held: Array<{ pageId: string; closed?: true }> } | Rebase;
      return { answered, cost: await measured(ctx) };
    });
  }

  /** A watch of `pageId` as `user` reads it now, with what the read cost. */
  async watch(user: string, pageId: string, replicaId = REPLICA, epoch = 0) {
    return await this.as(user).run(async (ctx) => {
      const answered = (await ctx.runQuery(makeFunctionReference<"query">("app:pull"), {
        request: { kind: "watch", replicaId, epoch, runtime, pageId },
      })) as (PageResult & { split?: true }) | Rebase;
      return { answered, cost: await measured(ctx) };
    });
  }

  /** The replica's inbox as `user` reads it, with what the read cost. */
  async inbox(user: string, replicaId = REPLICA, epoch = 0) {
    const { answered, cost } = await this.listed(user, replicaId, epoch);
    if (!("pageIds" in answered)) throw new Error(`the inbox was answered ${answered.code}`);
    return { pageIds: answered.pageIds, cost };
  }

  /** The replica's inbox at `epoch`, answered as it is: its dirty pages, or a rebase. */
  async listed(user: string, replicaId = REPLICA, epoch = 0) {
    return await this.as(user).run(async (ctx) => {
      const answered = (await ctx.runQuery(makeFunctionReference<"query">("app:pull"), {
        request: { kind: "inbox", replicaId, epoch, runtime },
      })) as { pageIds: string[] } | Rebase;
      return { answered, cost: await measured(ctx) };
    });
  }

  /** An operator's call to one of the component's row-sync mutations, measured. */
  async operate<T>(name: string, args: Record<string, unknown>) {
    return await this.convex.run(async (ctx) => {
      const result = (await ctx.runMutation(child<"mutation">(name), args)) as T;
      return { result, cost: await measured(ctx) };
    });
  }

  /** Every pending job named `name`, including those the jobs schedule, until none is left. */
  async drain(name: string): Promise<Cost[]> {
    const costs: Cost[] = [];
    for (
      let jobs = await this.inspect<Job[]>("jobs", { name });
      jobs.length > 0;
      jobs = await this.inspect<Job[]>("jobs", { name })
    ) {
      for (const job of jobs) costs.push(await this.fanJob(job));
    }
    return costs;
  }

  /** Adds `count` pages to `user`'s replica that no write reaches, in bounded slices. */
  async fill(user: string, replicaId: string, count: number, dirty = false) {
    for (let start = 0; start < count; start += 1_000) {
      await this.as(user).run(async (ctx) => {
        await ctx.runMutation(child<"mutation">("inspect/fill"), {
          identity: (await identityAttribute(ctx)) ?? "",
          replicaId,
          count: Math.min(1_000, count - start),
          dirty,
        });
      });
    }
  }

  /** One replicated write under `user`, with what its transaction read and wrote. */
  async write(user: string, args: Record<string, unknown>) {
    return await this.as(user).run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:write"), {
        team: "a",
        user,
        title: "t",
        ...args,
      });
      return await measured(ctx);
    });
  }

  /** Copies a held page to `replicas` more replicas, numbered from `from`, in bounded slices. */
  async clone(pageId: string, from: number, replicas: number) {
    for (let start = 0; start < replicas; start += 500) {
      await this.convex.run(async (ctx) => {
        await ctx.runMutation(child<"mutation">("inspect/clone"), {
          pageId,
          from: from + start,
          replicas: Math.min(500, replicas - start),
        });
      });
    }
  }

  /** The fan jobs scheduled and not yet run; timers are faked, so none runs on its own. */
  async jobs(): Promise<Job[]> {
    return await this.inspect<Job[]>("jobs", {});
  }

  /** Runs one fan job as the scheduler would, measured, and retires its scheduled entry. */
  async fanJob(job: Job): Promise<Cost> {
    const cost = await this.convex.run(async (ctx) => {
      await ctx.runMutation(child<"mutation">(job.name.replace(":", "/")), job.args);
      return await measured(ctx);
    });
    await this.convex.run(async (ctx) => {
      await ctx.runMutation(child<"mutation">("inspect/cancel"), { id: job.id });
    });
    return cost;
  }

  /**
   * The fan jobs among the `recent` newest scheduled entries, run until none is pending: a write's
   * jobs without reading every entry the test has scheduled.
   */
  async fanRecent(recent = 4): Promise<void> {
    for (;;) {
      const jobs = await this.inspect<Job[]>("jobs", { recent });
      if (jobs.length === 0) return;
      for (const job of jobs) await this.fanJob(job);
    }
  }

  /** Every scheduled function, folds and fans alike, and those they schedule, run to the end. */
  async settle(): Promise<void> {
    await this.convex.finishAllScheduledFunctions(() => undefined);
  }

  /** Every fan job, including those the jobs schedule, until none is pending. */
  async fan(): Promise<Cost[]> {
    const costs: Cost[] = [];
    for (let jobs = await this.jobs(); jobs.length > 0; jobs = await this.jobs()) {
      for (const job of jobs) costs.push(await this.fanJob(job));
    }
    return costs;
  }

  async inspect<T>(
    name: "holders" | "holdersOf" | "pages" | "shapes" | "jobs",
    args: Record<string, unknown>,
  ) {
    return await this.convex.run(
      async (ctx) => (await ctx.runQuery(child<"query">(`inspect/${name}`), args)) as T,
    );
  }

  async seed(write: (ctx: GenericMutationCtx<GenericDataModel>) => Promise<void>) {
    await this.convex.run(write);
  }
}

export type Rebase = { code: "EMBEDDED_REBASE"; epoch: number };

/** What a watching replica's read answers: its pages at the snapshot and their registration. */
export type Snapshot = {
  pages: PageResult[];
  registration: { scope: { replicaId: string; epoch: number; identity?: string } } & Record<
    string,
    unknown
  >;
};

export type PageResult = {
  pageId: string;
  pending?: true;
  closed?: true;
  refused?: string;
  members: Array<{ table: string; rowId: string }>;
  changes: Array<{ op: string; table: string; rowId: string }>;
  removed: Array<{ table: string; rowId: string }>;
  resultRows: unknown[];
  result?: unknown;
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
