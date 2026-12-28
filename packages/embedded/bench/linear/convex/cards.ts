import { makeFunctionReference } from "convex/server";
import { type GenericId, v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { replicated } from "./_embedded/cards";

/** Card `n`, holding `note` when one is given; answers its id. */
export const seed = replicated.mutation({
  args: { n: v.number(), note: v.optional(v.string()) },
  handler: async (ctx, { n, note }) =>
    await ctx.db.insert("cards", note === undefined ? { n } : { n, note }),
});

/** The first `limit` cards by `n`, each with its note: a first read of one builds it in all. */
export const page = replicated.query({
  args: { limit: v.number() },
  handler: async (ctx, { limit }) =>
    (await ctx.db.query("cards").withIndex("by_n").take(limit)).map(({ n, note }) => ({
      n,
      note: note ?? null,
    })),
});

/** Card `n`'s note, `null` when it has none. */
export const one = replicated.query({
  args: { n: v.number() },
  handler: async (ctx, { n }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    return card === null ? null : { ...card, note: card.note ?? null };
  },
});

/** Card `n`'s note set to `note`, which its argument declares the note's whole value. */
export const note = replicated.mutation({
  args: { n: v.number(), note: e.text() },
  handler: async (ctx, { n, note }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    if (card !== null) await ctx.db.patch(card._id, { note });
    return null;
  },
});

/** Card `n`'s plain tag set to `tag`. */
export const tag = replicated.mutation({
  args: { n: v.number(), tag: v.string() },
  handler: async (ctx, { n, tag }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    if (card !== null) await ctx.db.patch(card._id, { tag });
    return null;
  },
});

/** Card `n`'s note set to `note`, its declared whole value, followed by its tag. */
export const tagged = replicated.mutation({
  args: { n: v.number(), note: e.text() },
  handler: async (ctx, { n, note }) => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    if (card !== null) await ctx.db.patch(card._id, { note: `${note}${card.tag ?? ""}` });
    return null;
  },
});

/**
 * The first `limit` cards' numbers as `locale` writes them, in its collation order: every card a
 * call into `Intl`, the first of a run reading the ICU module (docs/spec/runtime/intl.yaml,
 * Untouched).
 */
export const collated = replicated.query({
  args: { limit: v.number(), locale: v.string() },
  handler: async (ctx, { limit, locale }) => {
    const cards = await ctx.db.query("cards").withIndex("by_n").take(limit);
    const written = cards.map(({ n }) => (n * 1000.5).toLocaleString(locale));
    return written.sort(new Intl.Collator(locale, { numeric: true }).compare);
  },
});

const changing = makeFunctionReference<"mutation", { id: GenericId<"cards">; how: string }, string>(
  "cards:change",
);

/** Card `id`'s note cleared, its tag changed or the card deleted, its refusal caught and answered. */
export const change = replicated.mutation({
  args: { id: v.id("cards"), how: v.string() },
  handler: async (ctx, { id, how }) => {
    try {
      if (how === "clear") await ctx.db.patch(id, { note: undefined });
      else if (how === "retag") await ctx.db.patch(id, { tag: "changed" });
      else await ctx.db.delete(id);
      return "wrote";
    } catch (error) {
      return String((error as Error).message);
    }
  },
});

/** `change` in a nested call handed `documentsRead`, then the card's tag changed when `retag`. */
export const narrowed = replicated.mutation({
  args: {
    id: v.id("cards"),
    how: v.string(),
    documentsRead: v.optional(v.number()),
    retag: v.boolean(),
  },
  handler: async (ctx, { id, how, documentsRead, retag }): Promise<string> => {
    const said = await ctx.runMutation(
      changing,
      { id, how },
      documentsRead === undefined ? {} : { transactionLimits: { documentsRead } },
    );
    if (retag) await ctx.db.patch(id, { tag: "changed" });
    return said;
  },
});

const again = makeFunctionReference<
  "mutation",
  { id: GenericId<"cards">; hows: string[]; nested: boolean },
  string[]
>("cards:nearly");

const tagging = makeFunctionReference<"mutation", { n: number; tag: string }>("cards:tag");

/**
 * Marks with card 500, fills the transaction until `left` bytes of its writes are left, or not at
 * all, then does each of `hows`, answering what each said. A `nested` call marks nothing and
 * catches nothing.
 *
 * `insert` is the run's first into `pad`, so it opens that table's mint block, which only the
 * forecast of its push prices; `bare` is past `left` in the row it writes; `delete`, `note`,
 * `retag` and `both` write card `id`; `fill schedules` schedules all the device allows and
 * `schedule` one more; `fill queries` queries all the index ranges it allows; `spend` reads until fewer bytes are left to read than the push of a `store` reads;
 * `handed` retags in a call handed no bytes to write; `nested X` does `X` in a call of its own.
 */
export const nearly = replicated.mutation({
  args: {
    id: v.id("cards"),
    hows: v.array(v.string()),
    left: v.optional(v.number()),
    nested: v.optional(v.boolean()),
  },
  handler: async (ctx, { id, hows, left, nested }): Promise<string[]> => {
    if (!nested) await ctx.db.insert("cards", { n: 500 });
    const metrics = () => ctx.meta.getTransactionMetrics();
    const remaining = async () => (await metrics()).bytesWritten.remaining;
    if (left !== undefined) {
      let n = 1000;
      const filled = async (bytes: number) =>
        await ctx.db.insert("cards", { n: n++, tag: "x".repeat(bytes) });
      while ((await remaining()) > 1_100_000) await filled(1_000_000);
      await filled((await remaining()) - 300_000);
      // The last row lands on `left`: one of its size before it measures a row's overhead.
      const before = await remaining();
      await filled(1000);
      const overhead = before - (await remaining()) - 1000;
      await filled((await remaining()) - left - overhead);
    }
    const spend = async () => {
      for (const [n, floor] of [
        [8, 1_100_000],
        [9, 2_500],
        [1, 400],
      ] as const) {
        const card = await ctx.db
          .query("cards")
          .withIndex("by_n", (q) => q.eq("n", n))
          .unique();
        while (card !== null && (await metrics()).bytesRead.remaining > floor) {
          await ctx.db.get(card._id);
        }
      }
    };
    const queried = async () => {
      let n = 2000;
      while ((await metrics()).databaseQueries.remaining > 0) {
        await ctx.db
          .query("cards")
          .withIndex("by_n", (q) => q.eq("n", n++))
          .first();
      }
    };
    const schedule = () => ctx.scheduler.runAfter(0, tagging, { n: 1, tag: "x" });
    const does = async (how: string) => {
      if (how.startsWith("nested ")) {
        await ctx.runMutation(again, { id, hows: [how.slice(7)], nested: true });
      } else if (how === "handed") {
        await ctx.runMutation(
          again,
          { id, hows: ["retag"], nested: true },
          { transactionLimits: { bytesWritten: 0 } },
        );
      } else if (how === "insert") await ctx.db.insert("pad", { run: "refused", n: 7 });
      else if (how === "bare") await ctx.db.insert("cards", { n: 7, tag: "y".repeat(100_000) });
      else if (how === "delete") await ctx.db.delete(id);
      else if (how === "note") await ctx.db.patch(id, { note: "changed" });
      else if (how === "retag") await ctx.db.patch(id, { tag: "changed" });
      else if (how === "both") await ctx.db.patch(id, { note: "changed", tag: "changed" });
      else if (how === "schedule") await schedule();
      else if (how === "fill schedules") {
        let spare = (await metrics()).functionsScheduled.remaining;
        while (spare-- > 0) await schedule();
      } else if (how === "fill queries") await queried();
      else if (how === "spend") await spend();
      else if (how === "store") await ctx.storage.store(new Blob(["x"]));
    };
    const said: string[] = [];
    for (const how of hows) {
      try {
        await does(how);
        said.push("wrote");
      } catch (error) {
        if (nested) throw error;
        said.push(String((error as Error).message));
      }
    }
    return said;
  },
});

/** `run`'s `pad` rows. */
export const pads = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("pad")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

export const experimental_reuseContext = true;
