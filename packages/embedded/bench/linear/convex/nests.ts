import { makeFunctionReference } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { replicated, revisions } from "./_embedded/nests";
import type { Barrier } from "../../../../../docs/spec/mutations/online.yaml";
import type {
  Random,
  Rollback,
  Seated,
  Serial,
} from "../../../../../docs/spec/mutations/nested.yaml";
import type { Load } from "../../../../../docs/spec/runtime/meta.yaml";

/**
 * The `nested` check (`bench/nested.ts`): a replicated mutation whose nested calls each write a
 * row, the deployment's run seating its writes for them ({@link Seated}), at two scales,
 * and one whose large collaborative writes come before a nested call.
 */

const history = revisions("nests");

const written = makeFunctionReference<"mutation", { id: GenericId<"nests">; body: string }>(
  "nests:write",
);

/** `count` rows of the run from `from` on, each its body. */
export const seed = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number(), body: v.string() },
  handler: async (ctx, { run, from, count, body }) => {
    for (let n = from; n < from + count; n++) await ctx.db.insert("nests", { run, n, body });
    return null;
  },
});

/** One row's body written: each nested call of `fan` and `large`. */
export const write = replicated.internalMutation({
  args: { id: v.id("nests"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

/**
 * Each of the run's rows written by a nested call of its own, and what the transaction had spent
 * once they returned written to the first row.
 */
export const fan = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows) await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
    const first = rows[0];
    if (first === undefined) return null;
    const metrics = await ctx.meta.getTransactionMetrics();
    const spent = Object.fromEntries(
      Object.entries(metrics).map(([metric, { used }]) => [metric, used]),
    );
    await ctx.db.patch(first._id, { spent });
    return null;
  },
});

/**
 * The run's rows read, the first `writes` of them written whole by the caller, then the first by
 * a nested call; what the transaction had spent then written to the first row.
 */
export const large = replicated.mutation({
  args: { run: v.string(), writes: v.number() },
  handler: async (ctx, { run, writes }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows.slice(0, writes)) await ctx.db.patch(row._id, { body: `${row.body}!` });
    const first = rows[0];
    if (first === undefined) return null;
    await ctx.runMutation(written, { id: first._id, body: `${first.body}!?` });
    const metrics = await ctx.meta.getTransactionMetrics();
    const spent = Object.fromEntries(
      Object.entries(metrics).map(([metric, { used }]) => [metric, used]),
    );
    await ctx.db.patch(first._id, { spent });
    return null;
  },
});

const stamped = makeFunctionReference<"mutation", { id: GenericId<"nests">; n: number }>(
  "nests:stamp",
);

/** One row read and its plain column written with the text it read: each nested call of `spread`. */
export const stamp = replicated.internalMutation({
  args: { id: v.id("nests"), n: v.number() },
  handler: async (ctx, { id, n }) => {
    const row = await ctx.db.get(id);
    if (row !== null) await ctx.db.patch(id, { spent: { n, body: row.body } });
  },
});

/** One row's text written: the earlier record of `backed`. */
export const text = replicated.mutation({
  args: { id: v.id("nests"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
  },
});

/**
 * The first row stamped by a nested call, then read again: what it holds is written to the last
 * row's plain column, so the deployment shows what the caller read after the call ({@link Seated}).
 */
export const peek = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const [first] = rows;
    const last = rows.at(-1);
    if (first === undefined || last === undefined) return null;
    await ctx.runMutation(stamped, { id: first._id, n: first.n });
    const after = await ctx.db.get(first._id);
    await ctx.db.patch(last._id, { spent: { read: after?.spent ?? null } });
    return null;
  },
});

/** Every row's text written by the run, then its plain column by a nested call of its own. */
export const spread = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows) await ctx.db.patch(row._id, { body: `${row.body}!` });
    for (const row of rows) await ctx.runMutation(stamped, { id: row._id, n: row.n });
    return null;
  },
});

/** `fan`, then a revision checkpoint of each row once its nested calls returned. */
export const saves = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows) await ctx.runMutation(written, { id: row._id, body: `${row.body}!` });
    for (const row of rows) await history.create(ctx, row._id);
    return null;
  },
});

/** Two nested calls, the second chained off the first, neither awaited by the handler. */
export const chained = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const [first, second] = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    if (first === undefined || second === undefined) return null;
    void ctx
      .runMutation(written, { id: first._id, body: "a!" })
      .then(() => ctx.runMutation(written, { id: second._id, body: "a!" }));
    return null;
  },
});

const refusing = makeFunctionReference<"mutation", { id: GenericId<"nests"> }>("nests:refuse");

/** A row's body written, then the call refused: the nested call of `floating`. */
export const refuse = replicated.internalMutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    await ctx.db.patch(id, { body: "a!" });
    throw new ConvexError("refused");
  },
});

/** The first row's plain column written, then a nested call that throws, never awaited. */
export const floating = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const [first] = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    if (first === undefined) return null;
    await ctx.db.patch(first._id, { spent: { floating: 1 } });
    void ctx.runMutation(refusing, { id: first._id });
    return null;
  },
});

const listed = makeFunctionReference<"query", { run: string }, unknown[]>("nests:list");

/** {@link Serial} */
export const fifo = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const call = ctx.runQuery(listed, { run });
    await ctx.db.insert("nests", { run, n: 0, body: "caller" });
    return (await call).length;
  },
});

const keeping = makeFunctionReference<"mutation", { run: string; n: number }>("nests:kept");

/** Row `n` of the run inserted, then a revision checkpoint of it: each call of `keeps`. */
export const kept = replicated.internalMutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const id = await ctx.db.insert("nests", { run, n, body: "kept" });
    await history.create(ctx, id);
    return null;
  },
});

/** `calls` nested calls, each inserting and checkpointing a row, between checkpoints of the caller's. */
export const keeps = replicated.mutation({
  args: { run: v.string(), calls: v.number() },
  handler: async (ctx, { run, calls }) => {
    for (let n = 0; n < calls; n++) {
      const id = await ctx.db.insert("nests", { run, n: calls + n, body: "caller" });
      await history.create(ctx, id);
      await ctx.runMutation(keeping, { run, n });
    }
    return null;
  },
});

const born = makeFunctionReference<
  "mutation",
  { run: string; n: number; id: GenericId<"nests">; write: boolean }
>("nests:sibling");

/** Row `n` of the run inserted and row `id`'s body written, when `write`: each call of `siblings`. */
export const sibling = replicated.internalMutation({
  args: { run: v.string(), n: v.number(), id: v.id("nests"), write: v.boolean() },
  handler: async (ctx, { run, n, id, write }) => {
    if (!write) return null;
    await ctx.db.insert("nests", { run, n, body: "born" });
    await ctx.db.patch(id, { body: "a!" });
    return null;
  },
});

/** One nested call for each of the run's rows, all started before any returns. */
export const siblings = replicated.mutation({
  args: { run: v.string(), writes: v.array(v.boolean()) },
  handler: async (ctx, { run, writes }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    await Promise.all(
      rows.map((row, at) =>
        ctx.runMutation(born, {
          run,
          n: rows.length + at,
          id: row._id,
          write: writes[at] === true,
        }),
      ),
    );
    return null;
  },
});

type Shaped = { run: string; n: number };
const shaped = [
  makeFunctionReference<"mutation", Shaped, number>("nests:counted"),
  makeFunctionReference<"mutation", Shaped>("nests:thrown"),
  makeFunctionReference<"mutation", Shaped, string>("nests:named"),
] as const;

export const counted = replicated.internalMutation({
  args: { run: v.string(), n: v.number() },
  returns: v.number(),
  handler: async (ctx, { run, n }) => {
    await ctx.db.insert("nests", { run, n, body: "counted" });
    return n;
  },
});

/** Row `n` of the run inserted, then thrown, so the insert rolls back ({@link Rollback}). */
export const thrown = replicated.internalMutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    await ctx.db.insert("nests", { run, n, body: "thrown" });
    throw new ConvexError(`thrown ${n}`);
  },
});

export const named = replicated.internalMutation({
  args: { run: v.string(), n: v.number() },
  returns: v.string(),
  handler: async (ctx, { run, n }) => {
    await ctx.db.insert("nests", { run, n, body: "named" });
    return `row ${n}`;
  },
});

/** `calls` nested calls started together, or one at a time when `serial` ({@link Serial}). */
export const together = replicated.mutation({
  args: { run: v.string(), calls: v.number(), serial: v.boolean() },
  handler: async (ctx, { run, calls, serial }) => {
    const called = (n: number) => ctx.runMutation(shaped[n % 3] ?? shaped[0], { run, n });
    const settled: PromiseSettledResult<unknown>[] = [];
    if (serial)
      for (let n = 0; n < calls; n++)
        settled.push(
          await called(n).then(
            (value): PromiseSettledResult<unknown> => ({ status: "fulfilled", value }),
            (reason: unknown): PromiseSettledResult<unknown> => ({ status: "rejected", reason }),
          ),
        );
    else
      settled.push(
        ...(await Promise.allSettled(Array.from({ length: calls }, (_, n) => called(n)))),
      );
    const answers = settled.map((outcome) =>
      outcome.status === "fulfilled"
        ? outcome.value
        : outcome.reason instanceof ConvexError
          ? { thrown: String(outcome.reason.data) }
          : { failed: String(outcome.reason) },
    );
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const metrics = await ctx.meta.getTransactionMetrics();
    const spent = Object.fromEntries(
      Object.entries(metrics).map(([metric, { used }]) => [metric, used]),
    );
    return { answers, rows: rows.map(({ n, body }) => ({ n, body })), spent };
  },
});

const carrying = makeFunctionReference<"mutation", { parts: string[] }>("nests:carry");

export const carry = replicated.internalMutation({
  args: { parts: v.array(v.string()) },
  handler: () => null,
});

/** One nested call whose arguments are `bytes` characters of text in parts of a million. */
export const wide = replicated.mutation({
  args: { bytes: v.number() },
  handler: async (ctx, { bytes }) => {
    const parts = [];
    for (let left = bytes; left > 0; left -= 1_000_000)
      parts.push("x".repeat(Math.min(left, 1_000_000)));
    await ctx.runMutation(carrying, { parts });
    return null;
  },
});

/** What a device run started once the run's rows showed reads of them: its index and one id. */
export const seen = replicated.mutation({
  args: { run: v.string(), id: v.id("nests") },
  handler: async (ctx, { run, id }) => {
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return { rows: rows.length, got: (await ctx.db.get(id)) !== null };
  },
});

/** A shown row's body written, refused as an application refuses a row it cannot find. */
export const touch = replicated.mutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    if ((await ctx.db.get(id)) === null) throw new ConvexError("not found");
    await ctx.db.patch(id, { body: "touched" });
    return null;
  },
});

/** {@link Barrier}: `id`'s body as the run read it, written to `into`, a row its device never held. */
export const echo = replicated.mutation({
  args: { id: v.id("nests"), into: v.id("nests") },
  handler: async (ctx, { id, into }) => {
    if ((await ctx.db.get(into)) === null) throw new ConvexError("not held");
    const row = await ctx.db.get(id);
    await ctx.db.patch(into, { spent: { read: row?.body ?? null } });
    return null;
  },
});

/** The run's rows. */
export const list = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/** The run's row `n`. */
export const get = replicated.query({
  args: { run: v.string(), n: v.number() },
  handler: (ctx, { run, n }) =>
    ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique(),
});

const drawing = makeFunctionReference<"mutation", Record<string, never>, number>("nests:draw");

export const draw = replicated.internalMutation({
  args: {},
  returns: v.number(),
  handler: () => Math.random(),
});

/** `calls` nested calls, the caller drawing after each; each awaited first when `serial` ({@link Random}). */
export const drawn = replicated.mutation({
  args: { calls: v.number(), serial: v.boolean() },
  handler: async (ctx, { calls, serial }) => {
    const nested: Array<Promise<number>> = [];
    const caller: number[] = [];
    for (let n = 0; n < calls; n++) {
      const call = ctx.runMutation(drawing, {});
      if (serial) await call;
      nested.push(call);
      caller.push(Math.random());
    }
    return { nested: await Promise.all(nested), caller };
  },
});

/** The caller inserting while each of `calls` throwing nested calls runs ({@link Rollback}). */
export const pending = replicated.mutation({
  args: { run: v.string(), calls: v.number() },
  handler: async (ctx, { run, calls }) => {
    for (let n = 0; n < calls; n++) {
      const call = ctx.runMutation(shaped[1], { run, n }).catch(() => null);
      await Promise.resolve();
      await ctx.db.insert("nests", { run, n: calls + n, body: "caller" });
      await call;
    }
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return rows.map(({ n, body }) => ({ n, body }));
  },
});

const weighing = makeFunctionReference<"mutation", { run: string; rows: number; size: number }>(
  "nests:heavy",
);

export const heavy = replicated.internalMutation({
  args: { run: v.string(), rows: v.number(), size: v.number() },
  handler: async (ctx, { run, rows, size }) => {
    for (let n = 0; n < rows; n++) await ctx.db.insert("nests", { run, n, body: "x".repeat(size) });
  },
});

/** A nested call whose writes fit but whose return crosses the transaction's limits, caught. */
export const overflow = replicated.mutation({
  args: { run: v.string(), rows: v.number(), size: v.number() },
  handler: async (ctx, { run, rows, size }) =>
    await ctx.runMutation(weighing, { run, rows, size }).then(
      () => null,
      (error: unknown) => String(error),
    ),
});

export const size = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("nests")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).length,
});

/** A nested call refused for its arguments, caught, then one of a few bytes: its refusal or `null`. */
export const poisoned = replicated.mutation({
  args: { bytes: v.number() },
  handler: async (ctx, { bytes }) => {
    const parts = [];
    for (let left = bytes; left > 0; left -= 1_000_000)
      parts.push("x".repeat(Math.min(left, 1_000_000)));
    await ctx.runMutation(carrying, { parts }).catch(() => null);
    return await ctx.runMutation(carrying, { parts: ["x"] }).then(
      () => null,
      (error: unknown) => String(error),
    );
  },
});

/** A throwing nested call left unhandled past a checkpoint ({@link Serial}). */
export const dangling = replicated.mutation({
  args: { run: v.string(), n: v.number(), mode: v.string() },
  handler: async (ctx, { run, n, mode }) => {
    await ctx.db.insert("nests", { run, n, body: "caller" });
    const call = ctx.runMutation(shaped[1], { run, n });
    if (mode === "after") return null;
    await ctx.runQuery(listed, { run });
    if (mode === "caught") await call.catch(() => null);
    return null;
  },
});

const reading = makeFunctionReference<"mutation", Record<string, never>, number>("nests:late");

export const late = replicated.internalMutation({
  args: {},
  returns: v.number(),
  handler: async (ctx) => {
    await ctx.db.query("nests").first();
    return Math.random();
  },
});

/** {@link Random} */
export const overlapped = replicated.mutation({
  args: { overlap: v.boolean() },
  handler: async (ctx, { overlap }) => {
    const call = ctx.runMutation(reading, {});
    if (overlap) for (let n = 0; n < 3; n++) await Promise.resolve();
    else await call;
    const caller = Math.random();
    return { nested: await call, caller };
  },
});

/** {@link Serial} */
export const metadata = replicated.mutation({
  args: {},
  handler: async (ctx) => {
    const before = await ctx.meta.getFunctionMetadata();
    const call = ctx.runMutation(reading, {});
    for (let n = 0; n < 3; n++) await Promise.resolve();
    const during = await ctx.meta.getFunctionMetadata();
    await call;
    return [before.name, during.name];
  },
});

/** {@link Serial} */
export const stale = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    await ctx.db.insert("nests", { run, n: 0, body: "caller" });
    const call = ctx.runQuery(listed, { run }, { useStaleSnapshot: true });
    for (let n = 0; n < 3; n++) await Promise.resolve();
    const rows = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    await call;
    return rows.length;
  },
});

/** {@link Serial} */
export const scoped = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const id = await ctx.db.insert("nests", { run, n: 0, body: "caller" });
    const listing = revisions("nests").list(ctx, id, { numItems: 1, cursor: null });
    for (let n = 0; n < 3; n++) await Promise.resolve();
    const normalized = ctx.db.normalizeId("nests", id);
    await listing;
    return normalized === id;
  },
});

/** A nested call that throws and is caught, then a write of the caller's, `cycles` times. */
export const rolls = replicated.mutation({
  args: { run: v.string(), cycles: v.number() },
  handler: async (ctx, { run, cycles }) => {
    const [first] = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    if (first === undefined) return null;
    for (let n = 0; n < cycles; n++) {
      await ctx.runMutation(refusing, { id: first._id }).catch(() => undefined);
      await ctx.db.patch(first._id, { body: `${n}`.padEnd(512, "x") });
    }
    return null;
  },
});

/**
 * The run's row `n` with its optional held text `second` written, or removed where `second` is
 * absent.
 */
export const second = replicated.mutation({
  args: { run: v.string(), n: v.number(), second: v.optional(v.string()) },
  handler: async (ctx, { run, n, second }) => {
    const row = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
      .unique();
    if (row === null) return null;
    await ctx.db.patch(row._id, { second });
    return null;
  },
});

const ticked = makeFunctionReference<"mutation", { id: GenericId<"nests"> }>("nests:tick");

/** One row's text `third` written: the nested call of `nears`. */
export const tick = replicated.internalMutation({
  args: { id: v.id("nests") },
  handler: async (ctx, { id }) => {
    await ctx.db.patch(id, { third: "ticked" });
  },
});

/** `count` rows of the run from `from` on, each `bytes` long in its plain column. */
export const pads = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number(), bytes: v.number() },
  handler: async (ctx, { run, from, count, bytes }) => {
    for (let n = from; n < from + count; n++)
      await ctx.db.insert("nests", { run, n, body: "b", spent: "x".repeat(bytes) });
    return null;
  },
});

/**
 * `reads` rows of the run `pad` read, then row `n` of the run `target` written by a nested call,
 * and a row that says so, whose id it returns.
 */
export const nears = replicated.mutation({
  args: { n: v.number(), reads: v.number() },
  handler: async (ctx, { n, reads }) => {
    await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", "pad"))
      .take(reads);
    const target = await ctx.db
      .query("nests")
      .withIndex("by_run", (q) => q.eq("run", "target").eq("n", n))
      .unique();
    if (target === null) throw new Error(`no target ${n}`);
    await ctx.runMutation(ticked, { id: target._id });
    return await ctx.db.insert("parents", { run: "neared", n, status: "ran" });
  },
});

/** How many of `count` reads were made before one was refused, each of an index range of its own. */
const made = async (count: number, read: (n: number) => Promise<unknown>): Promise<number> => {
  let n = 0;
  try {
    for (; n < count; n++) await read(n);
  } catch {
    return n;
  }
  return n;
};
type Ranges = { key: string; count: number; row?: GenericId<"nests"> };
const ranges = { key: v.string(), count: v.number(), row: v.optional(v.id("nests")) };
type Next =
  | "insert"
  | "call"
  | "patch"
  | "schedule"
  | "scheduleOther"
  | "other"
  | "stale"
  | "staleNone"
  | "staleAt"
  | "job"
  | "url"
  | "cancel"
  | "cancelTwice"
  | "cancelOwn"
  | "cancelOwnDelete"
  | "cancelJob"
  | "jobCancelDelete"
  | "delete"
  | "pair"
  | "twice"
  | "named"
  | "stray"
  | "strayWhole";
const next = v.optional(
  v.union(
    v.literal("insert"),
    v.literal("call"),
    v.literal("patch"),
    v.literal("schedule"),
    v.literal("scheduleOther"),
    v.literal("other"),
    v.literal("stale"),
    v.literal("staleNone"),
    v.literal("staleAt"),
    v.literal("job"),
    v.literal("url"),
    v.literal("cancel"),
    v.literal("cancelTwice"),
    v.literal("cancelOwn"),
    v.literal("cancelOwnDelete"),
    v.literal("cancelJob"),
    v.literal("jobCancelDelete"),
    v.literal("delete"),
    v.literal("pair"),
    v.literal("twice"),
    v.literal("named"),
    v.literal("stray"),
    v.literal("strayWhole"),
  ),
);
/** What a call of `ranged` does with its job and its file, by its `next`. */
const ACTS: ReadonlyMap<Next | undefined, readonly string[]> = new Map([
  ["job", ["get"]],
  ["url", ["url"]],
  ["cancel", ["cancel"]],
  ["cancelTwice", ["cancel", "cancel"]],
  ["cancelOwn", ["own"]],
  ["cancelOwnDelete", ["own", "delete"]],
  ["cancelJob", ["cancel", "cancel", "get"]],
  ["jobCancelDelete", ["get", "cancel", "delete"]],
  ["delete", ["delete"]],
]);
const rangesMutation = makeFunctionReference<
  "mutation",
  Ranges & {
    next?: Next;
    owner?: GenericId<"parents">;
    limit?: number;
    job?: GenericId<"_scheduled_functions">;
    file?: GenericId<"_storage">;
  },
  number
>("nests:ranged");
const kindQuery = makeFunctionReference<"query", { run: string }>("kinds:get");
const kindMutation = makeFunctionReference<"mutation", Record<string, never>>("kinds:write");
const rangesQuery = makeFunctionReference<"query", Ranges, number>("nests:rangedQuery");

/**
 * The nested calls of `handed`: `row` read by its id, then `count` index ranges, and how many of
 * those were; the mutation's `next` then patches the row's text, inserts a row with a text, which
 * names `owner`, schedules a function of this module, or makes a nested call that reads nothing, on
 * a stale snapshot or not, and plain Convex counts no range for any of them; or schedules a
 * function of another module, one range, or calls a query of one that makes one range, two; or hands a
 * stale call no range, whose refusal it catches ({@link Load}); or gets `row` and `owner` together,
 * two ranges, `row` twice together, one, or `owner` alone, one; or patches or replaces `row` giving
 * the system's `embedded` field a value, one range plain Convex reads before it judges the field, and
 * answers 100 more where the range was refused; or answers instead how many of `count`
 * ranges a stale call makes, handed `limit` where there is one, or -1 where it is refused; or
 * does its {@link ACTS} with `job` and `file`, `own` a cancel of a job it schedules, and answers 100
 * more where it caught a refusal of one.
 */
export const ranged = replicated.internalMutation({
  args: {
    ...ranges,
    next,
    owner: v.optional(v.id("parents")),
    limit: v.optional(v.number()),
    job: v.optional(v.id("_scheduled_functions")),
    file: v.optional(v.id("_storage")),
  },
  handler: async (ctx, { key, count, row, next, owner, limit, job, file }): Promise<number> => {
    if (next === "staleAt")
      return await ctx
        .runQuery(
          rangesQuery,
          { key, count },
          {
            useStaleSnapshot: true,
            ...(limit === undefined ? {} : { transactionLimits: { databaseQueries: limit } }),
          },
        )
        .catch(() => -1);
    const stray = next === "stray" || next === "strayWhole";
    const asked = next === "patch" || next === "pair" || next === "twice" || stray;
    if (row !== undefined && !asked) await ctx.db.get(row);
    const answered = await made(count, (n) =>
      ctx.db
        .query("nests")
        .withIndex("by_run", (q) => q.eq("run", key).eq("n", n))
        .first(),
    );
    try {
      for (const act of ACTS.get(next) ?? [])
        if (act === "own")
          await ctx.scheduler.cancel(await ctx.scheduler.runAfter(3_600_000, drawing, {}));
        else if (act === "url" && file !== undefined) await ctx.storage.getUrl(file);
        else if (act === "delete" && file !== undefined) await ctx.storage.delete(file);
        else if (act === "get" && job !== undefined) await ctx.db.system.get(job);
        else if (act === "cancel" && job !== undefined) await ctx.scheduler.cancel(job);
        else throw new Error(`handed nothing to ${act}`);
    } catch (error) {
      if (!String(error).includes("Too many reads in a single function execution")) throw error;
      return answered + 100;
    }
    if (next === "insert")
      await ctx.db.insert("nests", {
        run: "handed",
        n: count,
        body: "a",
        ...(owner === undefined ? {} : { owner }),
      });
    if (next === "patch" && row === undefined) throw new Error("handed no row to patch");
    if (next === "patch" && row !== undefined) await ctx.db.patch(row, { body: `${count}` });
    if (stray) {
      const given = { run: "stray", n: count, body: "a", embedded: 1 };
      const db = Object(ctx.db);
      const write: unknown = Reflect.get(db, next === "stray" ? "patch" : "replace");
      if (typeof write !== "function") throw new Error("no write");
      const caught = await Promise.resolve(Reflect.apply(write, db, [row, given])).then(
        () => "never",
        String,
      );
      if (caught.includes("Too many reads in a single function execution")) return answered + 100;
      if (!caught.includes("extra field `embedded`")) throw new Error(`refused ${caught}`);
    }
    if (next === "call") await ctx.runMutation(rangesMutation, { key, count: 0 });
    if (next === "stale")
      await ctx.runQuery(rangesQuery, { key, count: 0 }, { useStaleSnapshot: true });
    if (next === "staleNone") {
      const refused = await ctx
        .runQuery(
          rangesQuery,
          { key, count: 0 },
          { useStaleSnapshot: true, transactionLimits: { databaseQueries: 0 } },
        )
        .then(() => "never", String);
      if (!refused.includes("Too many reads in a single function execution (limit: 0)"))
        throw new Error(`refused ${refused}`);
    }
    if (next === "schedule") await ctx.scheduler.runAfter(3_600_000, drawing, {});
    if (next === "scheduleOther") await ctx.scheduler.runAfter(3_600_000, kindMutation, {});
    if (next === "other") await ctx.runQuery(kindQuery, { run: "handed" });
    if (next === "pair" || next === "twice" || next === "named") {
      if (owner === undefined || (row === undefined && next !== "named"))
        throw new Error("handed no row to get");
      if (next === "named") await ctx.db.get(owner);
      else if (row !== undefined)
        await Promise.all([ctx.db.get(row), next === "pair" ? ctx.db.get(owner) : ctx.db.get(row)]);
    }
    return answered;
  },
});
export const rangedQuery = replicated.query({
  args: ranges,
  handler: async (ctx, { key, count, row }) => {
    if (row !== undefined) await ctx.db.get(row);
    return await made(count, (n) =>
      ctx.db
        .query("nests")
        .withIndex("by_run", (q) => q.eq("run", key).eq("n", n))
        .first(),
    );
  },
});

/** A function scheduled an hour out: its job, which a call of `handed` cancels. */
export const job = replicated.mutation({
  args: {},
  handler: async (ctx) => await ctx.scheduler.runAfter(3_600_000, drawing, {}),
});

/**
 * `before` index ranges read, then a nested call handed 20 that asks for `count`, the first
 * `before` of them those its caller read where `again`; a row says how many it made, or -1 where it
 * was refused. `kept` first gives the call the row its caller read by its id or patched to the text
 * it holds, one it inserts a row naming, one a nested call before it inserted a row naming, or two
 * its caller found by an index alone, and throws where there is none. `limit` is the stale call's.
 * A call answers 1,000 more where it left `job` canceled and 2,000 more where it left `file` gone.
 */
export const handed = replicated.mutation({
  args: {
    n: v.number(),
    query: v.boolean(),
    before: v.number(),
    again: v.boolean(),
    count: v.number(),
    next,
    kept: v.optional(
      v.union(
        v.literal("read"),
        v.literal("patched"),
        v.literal("named"),
        v.literal("mentioned"),
        v.literal("ranged"),
      ),
    ),
    limit: v.optional(v.number()),
    job: v.optional(v.id("_scheduled_functions")),
    file: v.optional(v.id("_storage")),
  },
  handler: async (ctx, { n, query, before, again, count, next, kept, limit, job, file }) => {
    for (let at = 0; at < before; at++)
      await ctx.db
        .query("nests")
        .withIndex("by_run", (q) => q.eq("run", "caller").eq("n", at))
        .first();
    const held =
      kept === undefined
        ? null
        : await ctx.db
            .query("nests")
            .withIndex("by_run", (q) => q.eq("run", "kept"))
            .first();
    const owned = kept === "named" || kept === "mentioned" || kept === "ranged";
    const owner = owned
      ? await ctx.db
          .query("parents")
          .withIndex("by_run", (q) => q.eq("run", "handed"))
          .first()
      : null;
    if (kept !== undefined && (held === null || (owned && owner === null)))
      throw new Error(`handed no row ${kept}`);
    if (held !== null && kept === "read") await ctx.db.get(held._id);
    if (held !== null && kept === "patched") await ctx.db.patch(held._id, { body: held.body });
    if (owner !== null && kept === "mentioned")
      await ctx.runMutation(rangesMutation, {
        key: "called",
        count: 0,
        next: "insert",
        owner: owner._id,
      });
    const args = {
      key: again ? "caller" : "called",
      count,
      ...(held === null || kept === "named" || kept === "mentioned" ? {} : { row: held._id }),
    };
    const options = { transactionLimits: { databaseQueries: 20 } };
    const call = query
      ? ctx.runQuery(rangesQuery, args, options)
      : ctx.runMutation(
          rangesMutation,
          {
            ...args,
            ...(next === undefined ? {} : { next }),
            ...(owner === null ? {} : { owner: owner._id }),
            ...(limit === undefined ? {} : { limit }),
            ...(job === undefined ? {} : { job }),
            ...(file === undefined ? {} : { file }),
          },
          options,
        );
    const answered = await call.catch(() => -1);
    const canceled = job !== undefined && (await ctx.db.system.get(job))?.state.kind === "canceled";
    const gone = file !== undefined && (await ctx.db.system.get(file)) === null;
    const ranges = answered + (canceled ? 1000 : 0) + (gone ? 2000 : 0);
    await ctx.db.insert("parents", { run: "handed", n, status: `${ranges}` });
    return ranges;
  },
});

export const experimental_reuseContext = true;
