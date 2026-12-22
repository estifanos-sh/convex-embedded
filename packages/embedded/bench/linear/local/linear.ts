import { makeFunctionReference } from "convex/server";
import { ConvexError, v, type GenericId } from "convex/values";

import { local } from "../convex/_embedded/local";

const issue = v.object({
  key: v.string(),
  team: v.string(),
  state: v.string(),
  assignee: v.string(),
  priority: v.number(),
  sortOrder: v.number(),
  title: v.string(),
  description: v.string(),
  createdAt: v.number(),
  updatedAt: v.number(),
});

export const insertIssues = local.mutation({
  args: { rows: v.array(issue) },
  handler: async (ctx, { rows }) => {
    const ids: GenericId<"issues">[] = [];
    for (const row of rows) ids.push(await ctx.db.insert("issues", row));
    return ids;
  },
});

export const insertLabels = local.mutation({
  args: { rows: v.array(v.object({ key: v.string(), name: v.string(), color: v.string() })) },
  handler: async (ctx, { rows }) => {
    const ids: GenericId<"labels">[] = [];
    for (const row of rows) ids.push(await ctx.db.insert("labels", row));
    return ids;
  },
});

export const insertIssueLabels = local.mutation({
  args: { rows: v.array(v.object({ issue: v.id("issues"), label: v.id("labels") })) },
  handler: async (ctx, { rows }) => {
    for (const row of rows) await ctx.db.insert("issueLabels", row);
    return null;
  },
});

export const insertComments = local.mutation({
  args: {
    rows: v.array(
      v.object({
        issue: v.id("issues"),
        author: v.string(),
        body: v.string(),
        createdAt: v.number(),
      }),
    ),
  },
  handler: async (ctx, { rows }) => {
    for (const row of rows) await ctx.db.insert("comments", row);
    return null;
  },
});

export const issuesPage = local.query({
  args: { cursor: v.union(v.string(), v.null()), numItems: v.number() },
  handler: (ctx, { cursor, numItems }) => ctx.db.query("issues").paginate({ cursor, numItems }),
});

export const list = local.query({
  args: { team: v.string(), state: v.string(), limit: v.number() },
  handler: (ctx, { team, state, limit }) =>
    ctx.db
      .query("issues")
      .withIndex("by_team_state", (q) => q.eq("team", team).eq("state", state))
      .take(limit),
});

export const byLabel = local.query({
  args: { label: v.id("labels"), limit: v.number() },
  handler: async (ctx, { label, limit }) => {
    const links = await ctx.db
      .query("issueLabels")
      .withIndex("by_label", (q) => q.eq("label", label))
      .take(limit);
    return Promise.all(links.map((link) => ctx.db.get(link.issue)));
  },
});

export const get = local.query({
  args: { id: v.id("issues") },
  handler: (ctx, { id }) => ctx.db.get(id),
});

export const detail = local.query({
  args: { id: v.id("issues") },
  handler: async (ctx, { id }) => {
    const [row, links, comments] = await Promise.all([
      ctx.db.get(id),
      ctx.db
        .query("issueLabels")
        .withIndex("by_issue", (q) => q.eq("issue", id))
        .collect(),
      ctx.db
        .query("comments")
        .withIndex("by_issue", (q) => q.eq("issue", id))
        .collect(),
    ]);
    const labels = await Promise.all(links.map((link) => ctx.db.get(link.label)));
    return { issue: row, labels, comments };
  },
});

export const update = local.mutation({
  args: { id: v.id("issues"), priority: v.number(), updatedAt: v.number() },
  handler: async (ctx, { id, priority, updatedAt }) => {
    await ctx.db.patch(id, { priority, updatedAt });
    return null;
  },
});

/** An assignee's issues by `updatedAt`: the race reads it only to verify what writes moved. */
export const assigned = local.query({
  args: { assignee: v.string(), limit: v.number() },
  handler: (ctx, { assignee, limit }) =>
    ctx.db
      .query("issues")
      .withIndex("by_assignee", (q) => q.eq("assignee", assignee))
      .take(limit),
});

/** A write of `strays`, a table no schema names, which no local function reaches. */
export const strayWrite = local.mutation({
  args: {},
  handler: async (ctx) => {
    const insert: unknown = Reflect.get(ctx.db, "insert");
    if (typeof insert !== "function") return null;
    const id: unknown = await Reflect.apply(insert, ctx.db, ["strays", {}]);
    return typeof id === "string" ? id : null;
  },
});

/** A vector search of `strays`, refused as every local reach of it is. */
export const straySearch = local.action({
  args: {},
  handler: async (ctx) => {
    const search: unknown = Reflect.get(ctx, "vectorSearch");
    if (typeof search !== "function") return null;
    const found: unknown = await Reflect.apply(search, ctx, ["strays", "by_x", { vector: [1] }]);
    return Array.isArray(found) ? found.length : null;
  },
});

/** A mutation that refuses its caller. */
export const refuse = local.mutation({
  args: {},
  handler: () => {
    throw new ConvexError("taken");
  },
});

const refusing = makeFunctionReference<"mutation", Record<string, never>, null>(
  "local/linear:refuse",
);
const reaching = makeFunctionReference<"mutation", { name: string; id: string }, null>(
  "reads:reach",
);

/** What an action caught of each mutation it called that refused: one of the application's, one
 * that reached a device-only table. */
export const crossed = local.action({
  args: {},
  handler: async (ctx) => {
    const told = (error: unknown) =>
      error instanceof ConvexError
        ? { said: String(error), data: error.data }
        : { plain: String(error) };
    return JSON.stringify([
      await ctx.runMutation(refusing, {}).catch(told),
      await ctx.runMutation(reaching, { name: "query", id: "" }).catch(told),
    ]);
  },
});

/** An action asleep for `ms`, which the scale gates start in numbers and leave sleeping. */
export const sleeper = local.action({
  args: { ms: v.number() },
  handler: async (_ctx, { ms }) => {
    await new Promise<void>((wake) => setTimeout(wake, ms));
    return null;
  },
});

const rowsOf = makeFunctionReference<"query", { count: number }, { key: string; n: number }[]>(
  "local/linear:rows",
);

/** `count` rows built in the handler, held to a declared validator. */
export const rows = local.query({
  args: { count: v.number() },
  returns: v.array(v.object({ key: v.string(), n: v.number() })),
  handler: (_ctx, { count }) => Array.from({ length: count }, (_, n) => ({ key: `row-${n}`, n })),
});

/** An action that reads `count` rows through a nested query and answers how many it got. */
export const rowsNested = local.action({
  args: { count: v.number() },
  handler: async (ctx, { count }) => {
    const found = await ctx.runQuery(rowsOf, { count });
    return Array.isArray(found) ? found.length : 0;
  },
});

/**
 * Locale-sensitive answers through `Intl`, which a device answers with ICU
 * (docs/spec/runtime/intl.yaml, Data): what `floor.ts train` runs so the engine's `Intl` paths are
 * trained.
 */
export const formatted = local.query({
  args: { at: v.number() },
  handler: async (_ctx, { at }) => [
    new Intl.NumberFormat("de-DE", { style: "currency", currency: "EUR" }).format(at / 7),
    new Intl.NumberFormat("en-IN", { maximumSignificantDigits: 3 }).format(at),
    new Intl.DateTimeFormat("en-US", {
      dateStyle: "full",
      timeStyle: "long",
      timeZone: "UTC",
    }).format(at),
    new Intl.DateTimeFormat("ja-JP", { timeZone: "Asia/Tokyo" }).format(at),
    new Date(at).toLocaleString("fr-FR", { timeZone: "Europe/Paris" }),
    new Date(at).toLocaleDateString(),
    at.toLocaleString(),
    ["zebra", "Äpfel", "apple", "Zoo"].sort(new Intl.Collator("de").compare).join(","),
    "résumé".localeCompare("resume", "fr"),
    new Intl.PluralRules("en-US").select(at % 3),
    new Intl.RelativeTimeFormat("en", { numeric: "auto" }).format(-1, "day"),
    new Intl.ListFormat("en", { type: "conjunction" }).format(["a", "b", "c"]),
    "İstanbul".toLocaleLowerCase("tr"),
    new Intl.DateTimeFormat().resolvedOptions().timeZone,
  ],
});
