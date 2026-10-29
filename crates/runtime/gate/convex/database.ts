// `ctx.db` as Convex defines it: writes, reads, queries, their order, ranges, filters, pages,
// and the errors each gives a wrong call. Each mutation starts from an empty table; ids and
// creation times differ between the runtimes, so rows answer what they determine.
import { makeFunctionReference, mutationGeneric, queryGeneric } from "convex/server";
import { ConvexError, v } from "convex/values";
import type { GenericMutationCtx, GenericDataModel } from "convex/server";

import { answer, caught } from "./lib.ts";

type Ctx = GenericMutationCtx<GenericDataModel>;

const fresh = async (ctx: Ctx, rows: Array<Record<string, unknown>>): Promise<string[]> => {
  for (const row of await ctx.db.query("items").collect()) await ctx.db.delete(row._id as never);
  const ids: string[] = [];
  for (const row of rows) ids.push(await ctx.db.insert("items", row as never));
  return ids;
};

const fields = (doc: unknown) => {
  if (doc === null || typeof doc !== "object") return doc;
  const { _id, _creationTime, ...rest } = doc as Record<string, unknown>;
  return { ...rest, id: typeof _id, creation: typeof _creationTime };
};

const ns = (docs: unknown[]) => docs.map((doc) => (doc as { n: number }).n);

const tryAll = async (probes: Array<() => unknown>): Promise<unknown[]> => {
  const out: unknown[] = [];
  for (const probe of probes) {
    try {
      out.push(await probe());
    } catch (error) {
      out.push(caught(error).replace(/\[[^\]]*\]/g, "[ids]"));
    }
  }
  return out;
};

export const writes = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const [id] = await fresh(ctx, [{ n: 1, tag: "a", nested: { a: 1, b: [1, 2] } }]);
    const out: unknown[] = [fields(await ctx.db.get(id! as never))];
    await ctx.db.patch(id! as never, { tag: "b", nested: undefined, flag: true } as never);
    out.push(fields(await ctx.db.get(id! as never)));
    await ctx.db.replace(
      id! as never,
      { n: 2, big: 7n, bytes: new Uint8Array([1, 2]).buffer } as never,
    );
    const replaced = (await ctx.db.get(id! as never)) as Record<string, unknown> | null;
    out.push(
      { ...(fields(replaced) as object), big: String(replaced?.big) },
      typeof replaced?.big,
      replaced?.bytes instanceof ArrayBuffer,
    );
    await ctx.db.delete(id! as never);
    out.push(await ctx.db.get(id! as never));
    return answer(out);
  },
});

export const queries = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, [
      { n: 3, tag: "x" },
      { n: 1, tag: "y" },
      { n: 2, tag: "x" },
      { n: 5 },
      { n: 4, tag: "x" },
    ]);
    const q = () => ctx.db.query("items");
    return answer([
      ns(await q().collect()),
      ns(await q().order("desc").collect()),
      ns(await q().withIndex("by_n").collect()),
      ns(await q().withIndex("by_n").order("desc").take(2)),
      ns(
        await q()
          .withIndex("by_n", (r) => r.gt("n", 1).lte("n", 4))
          .collect(),
      ),
      ns(
        await q()
          .withIndex("by_tag_n", (r) => r.eq("tag", "x"))
          .collect(),
      ),
      ns(
        await q()
          // @ts-expect-error -- the row calls what Convex's types refuse, for the error Convex throws
          .withIndex("by_tag_n", (r) => r.eq("tag", "x").gte("n", 3))
          .collect(),
      ),
      ns(
        await q()
          .withIndex("by_tag_n", (r) => r.eq("tag", undefined))
          .collect(),
      ),
      fields(await q().withIndex("by_n").first()),
      fields(
        await q()
          .withIndex("by_n", (r) => r.eq("n", 9))
          .first(),
      ),
      fields(
        await q()
          .withIndex("by_n", (r) => r.eq("n", 2))
          .unique(),
      ),
      ns(
        await q()
          .filter((f) => f.gt(f.field("n"), 2))
          .collect(),
      ),
      ns(
        await q()
          .filter((f) => f.eq(f.field("tag"), undefined))
          .collect(),
      ),
      ns(
        await q()
          .filter((f) =>
            f.or(f.eq(f.field("n"), 1), f.and(f.neq(f.field("tag"), "x"), f.gte(f.field("n"), 5))),
          )
          .collect(),
      ),
      ns(
        await q()
          .filter((f) => f.not(f.eq(f.mod(f.field("n"), 2), 0)))
          .collect(),
      ),
      ns(
        await q()
          .filter((f) => f.eq(f.add(f.field("n"), 1), f.mul(2, 2)))
          .collect(),
      ),
      ns(
        await q()
          .filter((f) => f.lt(f.neg(f.field("n")), -3))
          .collect(),
      ),
      ns(
        await q()
          .withIndex("by_n")
          .filter((f) => f.eq(f.field("tag"), "x"))
          .take(2),
      ),
    ]);
  },
});

export const iteration = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, [{ n: 1 }, { n: 2 }, { n: 3 }]);
    const seen: number[] = [];
    for await (const doc of ctx.db.query("items").withIndex("by_n")) {
      seen.push((doc as { n: number }).n);
      if (seen.length === 2) break;
    }
    const query = ctx.db.query("items").withIndex("by_n");
    // @ts-expect-error -- the row calls what Convex's types refuse, for the error Convex throws
    const first = await query.next();
    return answer([seen, first.done, (first.value as { n: number } | undefined)?.n]);
  },
});

export const page = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, [{ n: 1 }, { n: 2 }, { n: 3 }]);
    const first = await ctx.db
      .query("items")
      .withIndex("by_n")
      .paginate({ numItems: 2, cursor: null });
    return answer([ns(first.page), first.isDone, typeof first.continueCursor]);
  },
});

export const pageAfter = queryGeneric({
  args: {},
  handler: async (ctx) => {
    const first = await ctx.db
      .query("items")
      .withIndex("by_n")
      .order("desc")
      .paginate({ numItems: 5, cursor: null });
    return answer([
      ns(first.page),
      first.isDone,
      first.splitCursor === undefined ? "absent" : typeof first.splitCursor,
    ]);
  },
});

export const pages = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, [{ n: 1 }, { n: 2 }, { n: 3 }, { n: 4 }, { n: 5 }]);
    const out: unknown[] = [];
    let cursor: string | null = null;
    for (let k = 0; k < 4; k += 1) {
      const page = await ctx.db.query("items").withIndex("by_n").paginate({ numItems: 2, cursor });
      out.push([ns(page.page), page.isDone, typeof page.continueCursor]);
      if (page.isDone) break;
      cursor = page.continueCursor;
    }
    return answer(out);
  },
});

export const pagesTwice = queryGeneric({
  args: {},
  handler: async (ctx) => {
    const page = () =>
      ctx.db.query("items").withIndex("by_n").paginate({ numItems: 2, cursor: null });
    await page();
    try {
      await page();
    } catch (error) {
      return answer(reported(error));
    }
    return answer("paged twice");
  },
});

export const pagesNested = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const page = () =>
      ctx.db.query("items").withIndex("by_n").paginate({ numItems: 2, cursor: null });
    await page();
    await page();
    const nested = await ctx.runQuery(makeFunctionReference<"query">("database:pagesTwice"));
    return answer(["paged in the body twice", nested]);
  },
});

export const search = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, [
      { n: 1, text: "the quick brown fox", tag: "a" },
      { n: 2, text: "a lazy dog", tag: "b" },
      { n: 3, text: "quick quick dog", tag: "a" },
    ]);
    const found = await ctx.db
      .query("items")
      .withSearchIndex("search_text", (s) => s.search("text", "dog").eq("tag", "a"))
      .collect();
    return answer(ns(found));
  },
});

export const misuse = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const [id] = await fresh(ctx, [{ n: 1 }, { n: 1 }]);
    const db = ctx.db as unknown as Record<string, (...args: unknown[]) => unknown>;
    const query = ctx.db.query("items");
    return answer(
      await tryAll([
        () => db.get!(),
        () => db.get!(123),
        () =>
          ctx.db
            .query("items")
            .withIndex("by_n", (r) => r.eq("n", 1))
            .unique(),
        () => {
          const q = ctx.db.query("items").withIndex("by_n");
          q.order("asc");
          return q.order("desc");
        },
        // @ts-expect-error -- the row calls what Convex's types refuse, for the error Convex throws
        () => ctx.db.query("items").withIndex("by_n").order("asc").order("desc"),
        () => ctx.db.query("items").take(-1),
        () => ctx.db.query("items").take(1.5),
        () => ctx.db.query("items").paginate({ numItems: -1, cursor: null }),
        () => db.insert!("_scheduled_functions", {}),
        () => db.insert!("items", { n: 1, fn: () => 1 }),
        () => db.insert!("items", { n: 1, list: [undefined] }),
        () => db.patch!(id, { n: () => 1 }),
        () => ctx.db.normalizeId("items", "not an id"),
        () => ctx.db.normalizeId("items", id!) === id,
        () => ctx.db.normalizeId("_storage", "x"),
        // @ts-expect-error -- the row calls what Convex's types refuse, for the error Convex throws
        () => ctx.db.system.normalizeId("items", "x"),
        () => ctx.db.query("_storage"),
        // @ts-expect-error -- the row calls what Convex's types refuse, for the error Convex throws
        () => query.withIndex("by_n").withIndex as unknown,
        () =>
          ctx.db.query("items").withIndex("by_n", (r) => {
            r.eq("n", 1);
            return r.eq("n", 2);
          }),
        () => ctx.db.query("items").filter(undefined as never),
        () =>
          ctx.db
            .query("items")
            .withSearchIndex("search_text", (s) => s.search("text", "x"))
            // @ts-expect-error -- the row calls what Convex's types refuse, for the error Convex throws
            .order("asc"),
      ]),
    );
  },
});

export const helper = queryGeneric({
  args: {},
  handler: async (ctx) => answer(ns(await ctx.db.query("items").withIndex("by_n").collect())),
});

export const nestedWrite = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await ctx.db.insert("items", { n: 100 });
    return "nested";
  },
});

export const nested = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, [{ n: 2 }, { n: 1 }]);
    const read = await ctx.runQuery(makeFunctionReference<"query">("database:helper"));
    const wrote = await ctx.runMutation(makeFunctionReference<"mutation">("database:nestedWrite"));
    const after = ns(await ctx.db.query("items").withIndex("by_n").collect());
    return answer([read, wrote, after]);
  },
});

/**
 * What a nested call threw, as its caller's catch reads it: Convex prefixes the text with
 * `Uncaught ` and its name and follows it with the callee's stack, which the gate strips from a
 * function's own failure too.
 */
const reported = (error: unknown): string =>
  (caught(error).split("\n")[0] ?? "").replace(/^threw (\w+): Uncaught \1: /, "threw $1: ");

/** A nested mutation that writes, then throws: its caller's catch sees its writes undone. */
export const nestedThrow = mutationGeneric({
  args: { plain: v.optional(v.boolean()) },
  handler: async (ctx, { plain }) => {
    await ctx.db.insert("items", { n: 200 });
    const [first] = await ctx.db.query("items").withIndex("by_n").take(1);
    if (first !== undefined) await ctx.db.patch(first._id, { tag: "spoiled" });
    if (plain === true) throw new Error("spoiled");
    throw new ConvexError({ spoiled: true });
  },
});

export const nestedCaught = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, [{ n: 2 }, { n: 1 }]);
    const thrown = [];
    for (const plain of [false, true]) {
      try {
        await ctx.runMutation(makeFunctionReference<"mutation">("database:nestedThrow"), {
          plain,
        });
      } catch (error) {
        thrown.push([reported(error), error instanceof ConvexError ? error.data : null]);
      }
    }
    const wrote = await ctx.runMutation(makeFunctionReference<"mutation">("database:nestedWrite"));
    const after = (await ctx.db.query("items").withIndex("by_n").collect()).map(fields);
    return answer([thrown, wrote, after]);
  },
});

/** Bytes of each large row, nine of which fit Convex's 16 MiB a transaction writes. */
const LARGE = 1_000_000;

/** Inserts `count` large rows: the nested half of `nestedBound`. */
export const nestedLarge = mutationGeneric({
  args: { count: v.optional(v.number()) },
  handler: async (ctx, { count = 0 }) => {
    for (let n = 0; n < count; n += 1)
      await ctx.db.insert("items", { n: 300 + n, bytes: new ArrayBuffer(LARGE) });
    return count;
  },
});

/** A nested call's writes count toward its caller's transaction limits: neither half crosses one. */
export const nestedBound = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    await fresh(ctx, []);
    const ids = [];
    for (let n = 0; n < 9; n += 1)
      ids.push(await ctx.db.insert("items", { n, bytes: new ArrayBuffer(LARGE) }));
    try {
      await ctx.runMutation(makeFunctionReference<"mutation">("database:nestedLarge"), {
        count: 9,
      });
    } catch (error) {
      // The rows this call keeps are deleted unread, so the rows after it start from no row.
      for (const id of ids) await ctx.db.delete(id);
      return answer(reported(error));
    }
    return answer("written");
  },
});

export const context = mutationGeneric({
  args: {},
  handler: async (ctx) => {
    const scheduled = await ctx.scheduler.runAfter(
      60_000,
      makeFunctionReference<"mutation">("database:nestedWrite"),
      {},
    );
    await ctx.scheduler.cancel(scheduled);
    const meta = await ctx.meta.getFunctionMetadata();
    return answer([
      typeof scheduled,
      await ctx.auth.getUserIdentity(),
      meta,
      Object.keys(ctx).sort(),
      Object.keys(ctx.db).sort(),
      typeof ctx.db.vars?.commitTs,
    ]);
  },
});
