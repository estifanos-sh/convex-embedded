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

/**
 * Fills the transaction until `left` bytes of its writes are left, or not at all, then writes each
 * of `hows`, answering what each said; a refusal is caught unless `rethrow`. `insert` is the run's
 * first into `pad`, so it opens that table's mint block, which only the forecast of its push
 * prices; `bare` is past `left` in the row it writes; `delete` deletes card `id`.
 */
export const nearly = replicated.mutation({
  args: {
    id: v.id("cards"),
    hows: v.array(v.string()),
    left: v.optional(v.number()),
    rethrow: v.boolean(),
  },
  handler: async (ctx, { id, hows, left, rethrow }) => {
    const remaining = async () => (await ctx.meta.getTransactionMetrics()).bytesWritten.remaining;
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
    const said: string[] = [];
    for (const how of hows) {
      try {
        if (how === "insert") await ctx.db.insert("pad", { run: "refused", n: 7 });
        else if (how === "bare") await ctx.db.insert("cards", { n: 7, tag: "y".repeat(100_000) });
        else await ctx.db.delete(id);
        said.push("wrote");
      } catch (error) {
        if (rethrow) throw error;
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
