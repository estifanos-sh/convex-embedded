/**
 * The `paired` stage's deployment writes (`bench/core/src/scale/paired.rs`), run by the oracle's
 * socket through the bench application's replicated builders as another client's mutation: a room
 * row's audience field written again by the deployment's own code, so its cell takes a synthesized
 * source beside the frame that inserted the row (docs/spec/sync/peers.yaml, Ranked), the row's
 * last cell by name naming the unit's second source; and the audience row itself written again,
 * its own room's row, whose unit the deployment renders as it does a room table's
 * (docs/spec/sync/peers.yaml, Projected); and the audience row's tree pruned of a node a device
 * moved, so its push is rejected (docs/spec/sync/peers.yaml, Released).
 */
import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { replicated } from "../linear/convex/_embedded/vaults";
import { pay } from "../linear/convex/schema";

/** The secret `id`'s vault written again as it stands. */
export const touch = replicated.mutation({
  args: { id: v.id("secrets") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get("secrets", id);
    if (row !== null) await ctx.db.patch("secrets", id, { vault: row.vault });
    return null;
  },
});

/** The vault `id`'s run written again as it stands. */
export const rename = replicated.mutation({
  args: { id: v.id("vaults") },
  handler: async (ctx, { id }) => {
    const row = await ctx.db.get("vaults", id);
    if (row !== null) await ctx.db.patch("vaults", id, { run: row.run });
    return null;
  },
});

/** The vault `id`'s keyed field set to `open` by the deployment's own code, as a deployment that
 * forges it would: its row root still states it keyed (docs/spec/sync/keys.yaml, Generation). */
export const unkey = replicated.mutation({
  args: { id: v.id("vaults") },
  handler: async (ctx, { id }) => {
    await ctx.db.patch("vaults", id, { kind: "open" });
    return null;
  },
});

/** Takes a pay sealed to `vault` and writes nothing: a keyless vault's plain pay is checked against
 * its inner validator where no write checks it (docs/spec/fields/sealed.yaml, Redacted). */
export const weigh = replicated.mutation({
  args: { vault: v.id("vaults"), pay },
  handler: () => null,
});

/** The secret `id`'s pay set back to `pay`, an envelope it held before, so a device's queued
 * computation over the pay it replaced is superseded at its replay. */
export const repay = replicated.mutation({
  args: { id: v.id("secrets"), vault: v.id("vaults"), pay },
  handler: async (ctx, { id, pay }) => {
    await ctx.db.patch("secrets", id, { pay });
    return null;
  },
});

/** The vault `id`'s tree without node `n`, so a device's queued move of it is refused at its
 * replay. */
export const prune = replicated.mutation({
  args: { id: v.id("vaults"), n: v.number() },
  handler: async (ctx, { id, n }) => {
    const row = await ctx.db.get("vaults", id);
    if (row !== null)
      await ctx.db.patch("vaults", id, {
        pages: (row.pages ?? []).filter((node) => node.n !== n),
      });
    return null;
  },
});

/** A vault of `kind` inserted by the deployment's own code, which roots no keyring, with a secret
 * holding `pay` plain when one is given: a sealed vault's is refused, an open one's written in the
 * transaction that inserts it (docs/spec/fields/sealed.yaml, Rooted). */
export const plant = replicated.mutation({
  args: {
    run: v.string(),
    kind: v.union(v.literal("open"), v.literal("sealed")),
    pay: v.optional(v.object({ owner: v.string(), salary: v.number() })),
  },
  handler: async (ctx, { run, kind, pay }) => {
    const vault = await ctx.db.insert("vaults", { run, kind });
    if (pay !== undefined)
      await ctx.db.insert("secrets", { vault, n: 1, pay: await ctx.open([], () => pay) });
    return vault;
  },
});

/** A secret holding `pay` plain inserted into the vault `vault` by the deployment's own code. */
export const stow = replicated.mutation({
  args: { vault: v.id("vaults"), pay: v.object({ owner: v.string(), salary: v.number() }) },
  handler: async (ctx, { vault, pay }) => {
    await ctx.db.insert("secrets", { vault, n: 1, pay: await ctx.open([], () => pay) });
    return null;
  },
});

/** An open vault inserted by the deployment's own code, with a secret holding `pay` and a memo
 * holding `text`, both plain, written in the transaction that inserts it. */
export const furnish = replicated.mutation({
  args: {
    run: v.string(),
    pay: v.object({ owner: v.string(), salary: v.number() }),
    text: v.string(),
  },
  handler: async (ctx, { run, pay, text }) => {
    const vault = await ctx.db.insert("vaults", { run, kind: "open" });
    const secret = await ctx.db.insert("secrets", {
      vault,
      n: 1,
      pay: await ctx.open([], () => pay),
    });
    const memo = await ctx.db.insert("memos", {
      vault,
      n: 1,
      memo: await ctx.open([], () => text),
    });
    return { vault, secret, memo };
  },
});

/** The secret `id` replaced whole by the deployment's own code, its pay `pay` plain. */
export const rewrite = replicated.mutation({
  args: { id: v.id("secrets"), pay: v.object({ owner: v.string(), salary: v.number() }) },
  handler: async (ctx, { id, pay }) => {
    const row = await ctx.db.get("secrets", id);
    if (row !== null)
      await ctx.db.replace("secrets", id, {
        vault: row.vault,
        n: row.n,
        pay: await ctx.open([], () => pay),
      });
    return null;
  },
});

/** The memo `id`'s collaborative text set to `text` plain by the deployment's own code, a patch of
 * that field alone. */
export const scrawl = replicated.mutation({
  args: { id: v.id("memos"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    await ctx.db.patch("memos", id, { memo: await ctx.open([], () => text) });
    return null;
  },
});

/** The secret `id` moved into the vault `vault` by the deployment's own code, its pay as it stands. */
export const rehome = replicated.mutation({
  args: { id: v.id("secrets"), vault: v.id("vaults") },
  handler: async (ctx, { id, vault }) => {
    await ctx.db.patch("secrets", id, { vault });
    return null;
  },
});

/** An open vault and a secret holding `pay` plain inserted by the deployment's own code, the vault
 * then made sealed, or deleted, in the same transaction. */
export const flip = replicated.mutation({
  args: {
    run: v.string(),
    pay: v.object({ owner: v.string(), salary: v.number() }),
    ending: v.union(v.literal("sealed"), v.literal("deleted")),
  },
  handler: async (ctx, { run, pay, ending }) => {
    const vault = await ctx.db.insert("vaults", { run, kind: "open" });
    await ctx.db.insert("secrets", { vault, n: 1, pay: await ctx.open([], () => pay) });
    if (ending === "sealed") await ctx.db.patch("vaults", vault, { kind: "sealed" });
    else await ctx.db.delete("vaults", vault);
    return null;
  },
});

/** `vaults:flipped` run as a nested call of the deployment's own code. */
export const nest = replicated.mutation({
  args: { run: v.string(), pay: v.object({ owner: v.string(), salary: v.number() }) },
  handler: async (ctx, args) => {
    await ctx.runMutation(
      makeFunctionReference<"mutation", typeof args, null>("vaults:flipped"),
      args,
    );
    return null;
  },
});

/** The memo `id`, which holds an envelope, moved into an open vault the same transaction inserts,
 * its collaborative text written plain there, then moved back to its own vault, all by the
 * deployment's own code. */
export const drift = replicated.mutation({
  args: { id: v.id("memos"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    const row = await ctx.db.get("memos", id);
    if (row === null) return null;
    const open = await ctx.db.insert("vaults", { run: "drift", kind: "open" });
    await ctx.db.patch("memos", id, { vault: open });
    await ctx.db.patch("memos", id, { memo: await ctx.open([], () => text) });
    await ctx.db.patch("memos", id, { vault: row.vault });
    return null;
  },
});

/** The vault `id` deleted by the deployment's own code. */
export const drop = replicated.mutation({
  args: { id: v.id("vaults") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete("vaults", id);
    return null;
  },
});
