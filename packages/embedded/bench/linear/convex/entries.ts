import { v } from "convex/values";

import { replicated } from "./_embedded/entries";

// The `unions` product check (`bench/unions.ts`): rows of a table its schema declares as a union
// of objects, written on a device and replayed by the deployment.

/** A posted entry of the run, naming `note` when given. */
export const post = replicated.mutation({
  args: { run: v.string(), amount: v.number(), note: v.optional(v.id("notes")) },
  handler: (ctx, { run, amount, note }) =>
    ctx.db.insert("entries", {
      run,
      kind: "posted",
      amount,
      ...(note === undefined ? {} : { note }),
    }),
});

/** A voided entry of the run. */
export const voided = replicated.mutation({
  args: { run: v.string(), reason: v.string() },
  handler: (ctx, { run, reason }) => ctx.db.insert("entries", { run, kind: "voided", reason }),
});

/** Inserts `entry` as given, which the table's validator refuses when no member holds it. */
export const forge = replicated.mutation({
  args: { entry: v.any() },
  handler: (ctx, { entry }) => ctx.db.insert("entries", entry),
});

/** The run's entries, in creation order. */
export const list = replicated.query({
  args: { run: v.string() },
  handler: (ctx, { run }) =>
    ctx.db
      .query("entries")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/** The entries naming `note`, read through the index on an id only posted entries declare. */
export const named = replicated.query({
  args: { note: v.id("notes") },
  handler: (ctx, { note }) =>
    ctx.db
      .query("entries")
      .withIndex("by_note", (q) => q.eq("note", note))
      .collect(),
});

/** The entries of `amount`, read through the index on a field only posted entries declare. */
export const amounted = replicated.query({
  args: { amount: v.number() },
  handler: (ctx, { amount }) =>
    ctx.db
      .query("entries")
      .withIndex("by_amount", (q) => q.eq("amount", amount))
      .collect(),
});

export const experimental_reuseContext = true;
