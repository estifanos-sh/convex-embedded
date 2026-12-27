import { getAuthUserId } from "@convex-dev/auth/server";
import { makeFunctionReference, paginationOptsValidator } from "convex/server";
import { ConvexError, type GenericId, type Infer, v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { type MutationCtx, type QueryCtx, replicated, revisions } from "./_embedded/vaults";
import {
  aside as sealedAside,
  attachment,
  memo as sealedMemo,
  note as sealedNote,
  outline as sealedOutline,
  pay as sealedPay,
} from "./schema";

/** Removes `user` from `vault`, which only a member may. */
export const remove = replicated.mutation({
  args: { vault: v.id("vaults"), user: v.string() },
  handler: async (ctx, { vault, user }) => {
    const caller = await getAuthUserId(ctx);
    const rows = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault))
      .collect();
    if (!rows.some((row) => row.user === caller)) throw new ConvexError({ code: "NOT_A_MEMBER" });
    for (const row of rows) if (row.user === user) await ctx.db.delete(row._id);
  },
});

/** `user`'s membership row of `from` moved to `to`, which only a member of `from` may. */
export const rehome = replicated.mutation({
  args: { from: v.id("vaults"), to: v.id("vaults"), user: v.string() },
  handler: async (ctx, { from, to, user }) => {
    await member(ctx, from);
    const row = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", from).eq("user", user))
      .first();
    if (row === null) throw new ConvexError({ code: "NOT_A_MEMBER" });
    await ctx.db.patch(row._id, { vault: to });
  },
});

/** Throws unless the caller is a member of `vault`. */
async function member(ctx: QueryCtx, vault: GenericId<"vaults">): Promise<void> {
  const caller = await getAuthUserId(ctx);
  const rows = await ctx.db
    .query("vaultMembers")
    .withIndex("by_vault_and_user", (q) => q.eq("vault", vault))
    .collect();
  if (!rows.some((row) => row.user === caller)) throw new ConvexError({ code: "NOT_A_MEMBER" });
}

/** `user` seated in `vault` where `sits`, his rows of it deleted otherwise, refused once the
 * deployment flagged `run` (docs/spec/sync/keys.yaml, Owed). */
export const sit = replicated.mutation({
  args: { vault: v.id("vaults"), user: v.string(), sits: v.boolean(), run: v.string() },
  handler: async (ctx, { vault, user, sits, run }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    await member(ctx, vault);
    if (sits) {
      await ctx.db.insert("vaultMembers", { vault, user });
      return;
    }
    const rows = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault).eq("user", user))
      .collect();
    for (const row of rows) await ctx.db.delete(row._id);
  },
});

/** `vault`'s memo `n` written `text`, inserted where it holds none, which only its member may, refused
 * once the deployment flagged `run`. */
export const memo = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), text: sealedMemo, run: v.optional(v.string()) },
  handler: async (ctx, { vault, n, text, run }) => {
    if (run !== undefined && (await flagged(ctx, run)))
      throw new ConvexError({ code: "REFUSED", run });
    await member(ctx, vault);
    const held = await ctx.db
      .query("memos")
      .withIndex("by_vault", (q) => q.eq("vault", vault).eq("n", n))
      .unique();
    if (held === null) return await ctx.db.insert("memos", { vault, n, memo: text });
    await ctx.db.patch(held._id, { memo: text });
    return held._id;
  },
});

/**
 * Moves `memo` into `vault`, which only a member of both its vault and `vault` may: its text is
 * sealed again to `vault`'s members (docs/spec/sync/peers.yaml, Departed).
 */
export const move = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults") },
  handler: async (ctx, { memo, vault }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.patch(memo, { vault });
    return null;
  },
});

/** The memo numbered `n` in whichever vault holds it, a read naming no vault: the `forged` check's. */
export const memoAt = replicated.query({
  args: { n: v.number() },
  handler: async (ctx, { n }) =>
    await ctx.db
      .query("memos")
      .filter((q) => q.eq(q.field("n"), n))
      .first(),
});

/** `memo` by its id, a point read a device holding the row answers itself: the `forged` check's. */
export const memoGet = replicated.query({
  args: { memo: v.id("memos") },
  handler: async (ctx, { memo }) => await ctx.db.get(memo),
});

/**
 * `memo`'s text replaced by `text`, sealed to `vault`, the vault the caller's device lists it in, as
 * an app edits a row it shows; only a member of the memo's own vault may: the `forged` check's.
 */
export const edit = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults"), text: sealedMemo },
  handler: async (ctx, { memo, text }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await ctx.db.patch(memo, { memo: text });
    return null;
  },
});

/**
 * `memo`'s text replaced by `text`, which the run seals itself by a `ctx.open` over the memo's own
 * envelope, as an app seals a value it makes; only a member of the memo's vault may: the `forged`
 * check's.
 */
export const rewrite = replicated.mutation({
  args: { memo: v.id("memos"), text: v.string() },
  handler: async (ctx, { memo, text }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await ctx.db.patch(memo, { memo: await ctx.open([row.memo], () => text) });
    return null;
  },
});

/** Moves `memo` into `vault` by a nested call of {@link move}, writing nothing itself. */
export const moveNested = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults") },
  handler: async (ctx, args) => {
    await ctx.runMutation(makeFunctionReference<"mutation">("vaults:move"), args);
    return null;
  },
});

/**
 * Moves `memo` into `vault` beside a `pad` of `length` characters, the vaults `also` names, and
 * `keyed` and `label` where given: `"patched"`, or the error that refused the patch, which it
 * catches.
 */
export const memoPadded = replicated.mutation({
  args: {
    memo: v.id("memos"),
    vault: v.id("vaults"),
    length: v.number(),
    also: v.optional(v.array(v.id("vaults"))),
    keyed: v.optional(
      v.union(v.object({ vault: v.id("vaults") }), v.record(v.string(), v.id("vaults"))),
    ),
    label: v.optional(v.string()),
  },
  handler: async (ctx, { memo, vault, length, also, keyed, label }) => {
    try {
      await ctx.db.patch(memo, { vault, pad: "p".repeat(length), also, keyed, label });
      return "patched";
    } catch (error) {
      return String(error);
    }
  },
});

/** `memo` moved to `vault` beside a plain `pad` of `length`, a refusal of the patch left to fail the call. */
export const memoMoved = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults"), length: v.number() },
  handler: async (ctx, { memo, vault, length }) => {
    await ctx.db.patch(memo, { vault, pad: "p".repeat(length) });
    return "patched";
  },
});

/** `memo`'s plain `pad` and its merged `lines`, written by one patch. */
export const memoLined = replicated.mutation({
  args: { memo: v.id("memos"), length: v.number(), line: v.string() },
  handler: async (ctx, { memo, length, line }) => {
    await ctx.db.patch(memo, { pad: "p".repeat(length), lines: [{ text: line }] });
    return null;
  },
});

/** `memo`'s merged `lines` written alone, by itself or by a nested call of this. */
export const reline = replicated.mutation({
  args: { memo: v.id("memos"), line: v.string(), nested: v.boolean() },
  handler: async (ctx, { memo, line, nested }) => {
    if (nested)
      await ctx.runMutation(makeFunctionReference<"mutation">("vaults:reline"), {
        memo,
        line,
        nested: false,
      });
    else await ctx.db.patch(memo, { lines: [{ text: line }] });
    return null;
  },
});

/** A revision's origin, code and the refusal its data names, as the revision queries spell it. */
const spelled = ({ origin, code, data }: { origin: string; code?: string; data?: unknown }) => {
  const refusal: unknown = Reflect.get(Object(data), "refusal");
  return `${origin}:${code ?? ""}${typeof refusal === "string" ? `:${refusal}` : ""}`;
};

/** Each of `memo`'s revisions, newest first, {@link spelled}. */
export const memoRevisions = replicated.query({
  args: { memo: v.id("memos") },
  handler: async (ctx, { memo }) =>
    (await revisions("memos").list(ctx, memo, { numItems: 10, cursor: null })).page.map(spelled),
});

/** Each of the file row `file`'s revisions, as {@link memoRevisions}. */
export const fileRevisions = replicated.query({
  args: { file: v.id("sealedFiles") },
  handler: async (ctx, { file }) =>
    (await revisions("sealedFiles").list(ctx, file, { numItems: 10, cursor: null })).page.map(
      spelled,
    ),
});

/** `memo`'s plain `pad` rewritten, by itself or by a nested call of this. */
export const repad = replicated.mutation({
  args: { memo: v.id("memos"), pad: v.string(), nested: v.boolean() },
  handler: async (ctx, { memo, pad, nested }) => {
    if (nested)
      await ctx.runMutation(makeFunctionReference<"mutation">("vaults:repad"), {
        memo,
        pad,
        nested: false,
      });
    else await ctx.db.patch(memo, { pad });
    return null;
  },
});

/** Moves each memo into its vault in one call, which only a member of every vault named may
 * (docs/spec/sync/peers.yaml, Departed). */
export const moveEach = replicated.mutation({
  args: { moves: v.array(v.object({ memo: v.id("memos"), vault: v.id("vaults") })) },
  handler: async (ctx, { moves }) => {
    for (const { memo, vault } of moves) {
      const row = await ctx.db.get(memo);
      if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
      await member(ctx, row.vault);
      await member(ctx, vault);
      await ctx.db.patch(memo, { vault });
    }
    return null;
  },
});

/** `memo` given the sealed text of `like`, then moved into its vault: a run that holds no key and
 * writes text sealed to the vault it moves to (docs/spec/fields/sealed.yaml, Audience). */
export const moveLike = replicated.mutation({
  args: { memo: v.id("memos"), like: v.id("memos") },
  handler: async (ctx, { memo, like }) => {
    const [row, held] = [await ctx.db.get(memo), await ctx.db.get(like)];
    if (row === null || held === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await member(ctx, held.vault);
    await ctx.db.patch(memo, { memo: held.memo });
    await ctx.db.patch(memo, { vault: held.vault });
    return null;
  },
});

/** `memo` given the sealed text of `like`, a memo of its own vault, then moved into `vault`: a run
 * that holds no key and writes text sealed to the vault it leaves. */
export const moveUnder = replicated.mutation({
  args: { memo: v.id("memos"), like: v.id("memos"), vault: v.id("vaults") },
  handler: async (ctx, { memo, like, vault }) => {
    const [row, held] = [await ctx.db.get(memo), await ctx.db.get(like)];
    if (row === null || held === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.patch(memo, { memo: held.memo });
    await ctx.db.patch(memo, { vault });
    return null;
  },
});

/** `memo` moved into `vault` as an insert of its row there and a delete of the one it leaves. */
export const moveRemade = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults") },
  handler: async (ctx, { memo, vault }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.insert("memos", { vault, n: row.n, memo: row.memo });
    await ctx.db.delete(memo);
    return null;
  },
});

/** The file row `id` moved into `vault`, which only a member of both vaults may. */
export const moveFile = replicated.mutation({
  args: { id: v.id("sealedFiles"), vault: v.id("vaults") },
  handler: async (ctx, { id, vault }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.patch(id, { vault });
    return null;
  },
});

/** {@link moveFile}, the row given `file`, sealed to `vault`. */
export const moveFiled = replicated.mutation({
  args: { id: v.id("sealedFiles"), vault: v.id("vaults"), file: attachment },
  handler: async (ctx, { id, vault, file }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.patch(id, { vault, file });
    return null;
  },
});

/** {@link moveFile}, the row first given the file of `like`, a row of its own vault. */
export const moveFileUnder = replicated.mutation({
  args: { id: v.id("sealedFiles"), like: v.id("sealedFiles"), vault: v.id("vaults") },
  handler: async (ctx, { id, like, vault }) => {
    const [row, held] = [await ctx.db.get(id), await ctx.db.get(like)];
    if (row === null || held === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.patch(id, { file: held.file });
    await ctx.db.patch(id, { vault });
    return null;
  },
});

/** {@link moveFile} as an insert of the row in `vault` and a delete of the one it leaves. */
export const moveFileRemade = replicated.mutation({
  args: { id: v.id("sealedFiles"), vault: v.id("vaults") },
  handler: async (ctx, { id, vault }) => {
    const row = await ctx.db.get(id);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.insert("sealedFiles", { vault, n: row.n, file: row.file });
    await ctx.db.delete(id);
    return null;
  },
});

/** Row `n` of `vault`'s files, naming none yet. */
export const fileless = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number() },
  handler: async (ctx, { vault, n }) => await ctx.db.insert("sealedFiles", { vault, n }),
});

/** Row `n` of each of `vaults`' files, naming none yet, unless the vault holds one already. */
export const filed = replicated.mutation({
  args: { vaults: v.array(v.id("vaults")), n: v.number() },
  handler: async (ctx, { vaults, n }) => {
    for (const vault of vaults) {
      const held = await ctx.db
        .query("sealedFiles")
        .withIndex("by_vault", (q) => q.eq("vault", vault).eq("n", n))
        .first();
      if (held === null) await ctx.db.insert("sealedFiles", { vault, n });
    }
    return null;
  },
});

/** A vault of `run` that seals nothing, its caller its one member. */
export const keyless = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const caller = await getAuthUserId(ctx);
    if (caller === null) throw new ConvexError({ code: "SIGNED_OUT" });
    const vault = await ctx.db.insert("vaults", { run, kind: "open" });
    await ctx.db.insert("vaultMembers", { vault, user: caller });
    return vault;
  },
});

/** Inserts row `n` of `vault`'s ledger, naming vault `also` beside a `pad` of `length`. */
export const ledger = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), length: v.number(), also: v.array(v.id("vaults")) },
  handler: async (ctx, { vault, n, length, also }) => {
    await ctx.db.insert("ledgers", {
      vault,
      n,
      pay: { owner: "", salary: 0 },
      pad: "p".repeat(length),
      also,
    });
    return null;
  },
});

/** How many of `vault`'s ledger rows one read returns, or the error that refused it, caught. */
export const ledgersRead = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    try {
      const rows = await ctx.db
        .query("ledgers")
        .withIndex("by_vault", (q) => q.eq("vault", vault))
        .collect();
      return String(rows.length);
    } catch (error) {
      return String(error);
    }
  },
});

/** Moves `memo` into `vault`, refused once the deployment flagged `run`
 * (docs/spec/sync/pages.yaml, Rejected). */
export const moveUnless = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults"), run: v.string() },
  handler: async (ctx, { memo, vault, run }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.patch(memo, { vault });
    return null;
  },
});

/** Moves `memo` into `vault` as the deployment's own mutation, which no device frames
 * (docs/spec/sync/peers.yaml, Ranked), under the sealed text of `like`, a memo of `vault`, where
 * named, so its members open it. */
export const place = replicated.internalMutation({
  args: { memo: v.id("memos"), vault: v.id("vaults"), like: v.optional(v.id("memos")) },
  handler: async (ctx, { memo, vault, like }) => {
    const held = like === undefined ? null : await ctx.db.get(like);
    await ctx.db.patch(memo, held === null ? { vault } : { vault, memo: held.memo });
    return null;
  },
});

/** `secret` replaced whole by the deployment, its `n` alone changed and its sealed pay carried over
 * (docs/spec/sync/keys.yaml, Resealed). */
export const replaced = replicated.internalMutation({
  args: { secret: v.id("secrets"), n: v.number() },
  handler: async (ctx, { secret, n }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", secret });
    const { _id, _creationTime, ...kept } = row;
    await ctx.db.replace("secrets", _id, { ...kept, n });
    return null;
  },
});

/** `memo`'s `label` where it stands in `vault`, `none` where it has none and `elsewhere` where it
 * stands in another, which only a member of its vault may read: `read` numbers the `moved` row's
 * reads, so each is a query its device never asked the deployment. */
export const placed = replicated.query({
  args: { memo: v.id("memos"), vault: v.id("vaults"), read: v.number() },
  handler: async (ctx, { memo, vault }) => {
    const row = await ctx.db.get(memo);
    if (row === null) return "absent";
    await member(ctx, row.vault);
    return row.vault === vault ? (row.label ?? "none") : "elsewhere";
  },
});

/** {@link placed}, of `memo`'s `lines`, joined by commas. */
export const lines = replicated.query({
  args: { memo: v.id("memos"), vault: v.id("vaults"), read: v.number() },
  handler: async (ctx, { memo, vault }) => {
    const row = await ctx.db.get(memo);
    if (row === null) return "absent";
    await member(ctx, row.vault);
    return row.vault === vault ? (row.lines ?? []).map(({ text }) => text).join(",") : "elsewhere";
  },
});

/** {@link placed}, of `memo`'s `marks`, joined by commas. */
export const marks = replicated.query({
  args: { memo: v.id("memos"), vault: v.id("vaults"), read: v.number() },
  handler: async (ctx, { memo, vault }) => {
    const row = await ctx.db.get(memo);
    if (row === null) return "absent";
    await member(ctx, row.vault);
    return row.vault === vault
      ? (row.marks ?? []).map(({ sub }) => sub.join("+")).join(",")
      : "elsewhere";
  },
});

/** {@link placed}, of `memo`'s row, its sealed text opened. */
export const opened = replicated.query({
  args: { memo: v.id("memos"), vault: v.id("vaults"), read: v.number() },
  handler: async (ctx, { memo, vault }) => {
    const row = await ctx.db.get(memo);
    if (row === null) return "absent";
    await member(ctx, row.vault);
    return row.vault === vault ? row : "elsewhere";
  },
});

/** `line` added to `memo`'s `lines`, a list merged with other writes of it, which only a member of
 * its vault may, refused once the deployment flagged `run`. */
export const addLine = replicated.mutation({
  args: { memo: v.id("memos"), line: v.string(), run: v.string() },
  handler: async (ctx, { memo, line, run }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await ctx.db.patch(memo, { lines: [...(row.lines ?? []), { text: line }] });
    return null;
  },
});

/** `memo`'s `lines` removed whole, or written `empty`, refused as {@link addLine} is. */
export const unline = replicated.mutation({
  args: { memo: v.id("memos"), run: v.string(), empty: v.boolean() },
  handler: async (ctx, { memo, run, empty }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await ctx.db.patch(memo, { lines: empty ? [] : undefined });
    return null;
  },
});

/** `memo`, its vault's members and, once its label is `on`, the memos of `vault`, a range it reads by
 * that label: every row it reads, returned. */
export const turned = replicated.query({
  args: { memo: v.id("memos"), vault: v.id("vaults") },
  handler: async (ctx, { memo, vault }) => {
    const row = await ctx.db.get(memo);
    if (row === null) return null;
    const seats = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", row.vault))
      .collect();
    if (row.label !== "on") return { row, seats, under: [] };
    const under = await ctx.db
      .query("memos")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect();
    return { row, seats, under };
  },
});

/** Ledger row `ledger` and the memos of the vault it stands in: every row it reads, returned. */
export const shelf = replicated.query({
  args: { ledger: v.id("ledgers") },
  handler: async (ctx, { ledger }) => {
    const row = await ctx.db.get(ledger);
    if (row === null) return null;
    const under = await ctx.db
      .query("memos")
      .withIndex("by_vault", (q) => q.eq("vault", row.vault))
      .collect();
    return { row, under };
  },
});

/** Ledger row `ledger` moved to `vault`. */
export const reshelve = replicated.mutation({
  args: { ledger: v.id("ledgers"), vault: v.id("vaults") },
  handler: async (ctx, { ledger, vault }) => {
    await ctx.db.patch(ledger, { vault });
    return null;
  },
});

/** `n` added to `memo`'s `marks`, which only a member of its vault may, or `-n` once the deployment
 * flagged `run`: it then logs the mark's record with other ops than its device framed
 * (docs/spec/fields/log.yaml, Second). */
export const mark = replicated.mutation({
  args: { memo: v.id("memos"), n: v.number(), run: v.string() },
  handler: async (ctx, { memo, n, run }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    const sub = [(await flagged(ctx, run)) ? -n : n];
    await ctx.db.patch(memo, { marks: [...(row.marks ?? []), { sub }] });
    return null;
  },
});

/** `text` added to `memo`'s `marks` or `lines`, which only a member of its vault may, or, once the
 * deployment flagged `run`, nothing, and refused where `refuses`
 * (docs/spec/fields/log.yaml, Prepared, Spent). */
export const append = replicated.mutation({
  args: {
    memo: v.id("memos"),
    to: v.union(v.literal("marks"), v.literal("lines")),
    text: v.string(),
    run: v.string(),
    refuses: v.boolean(),
  },
  handler: async (ctx, { memo, to, text, run, refuses }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    if (await flagged(ctx, run)) {
      if (refuses) throw new ConvexError({ code: "FLAGGED", id: memo });
      return null;
    }
    if (to === "marks")
      await ctx.db.patch(memo, { marks: [...(row.marks ?? []), { sub: [Number(text)] }] });
    else await ctx.db.patch(memo, { lines: [...(row.lines ?? []), { text }] });
    return null;
  },
});

/** `memo`'s `marks` written whole, as its client shows them after its edit, which only a member of
 * its vault may (docs/spec/fields/base.yaml, Declared). */
export const remark = replicated.mutation({
  args: { memo: v.id("memos"), marks: e.list(v.object({ sub: e.list(v.number()) })) },
  handler: async (ctx, { memo, marks }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await ctx.db.patch(memo, { marks });
    return null;
  },
});

/** The numbers of `memo`'s first mark written as its client shows them, under no declared argument,
 * which only a member of its vault may (docs/spec/fields/log.yaml, Stated). */
export const handSub = replicated.mutation({
  args: { memo: v.id("memos"), sub: v.array(v.number()) },
  handler: async (ctx, { memo, sub }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    const [first, ...rest] = row.marks ?? [];
    await ctx.db.patch(memo, { marks: [{ ...first, sub }, ...rest] });
    return null;
  },
});

/** `n` added to `memo`'s `marks` by the application, on the deployment. */
export const joinMark = replicated.mutation({
  args: { memo: v.id("memos"), n: v.number() },
  handler: async (ctx, { memo, n }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await ctx.db.patch(memo, { marks: [...(row.marks ?? []), { sub: [n] }] });
    return null;
  },
});

/** `memo`'s plain `label` written, which only a member of its vault may. */
export const relabel = replicated.mutation({
  args: { memo: v.id("memos"), label: v.string() },
  handler: async (ctx, { memo, label }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await ctx.db.patch(memo, { label });
    return null;
  },
});

/**
 * `memo` labelled `label` once the secret `beside` stands, and its run counted, unless `memo` is
 * labelled `unless`, which it refuses, or `over`, whose run spends past Convex's limit of index
 * ranges. It writes `pay` nowhere: the `resealed` check seals it by an update of the application.
 */
export const shelve = replicated.mutation({
  args: {
    memo: v.id("memos"),
    vault: v.id("vaults"),
    beside: v.id("secrets"),
    run: v.string(),
    label: v.string(),
    unless: v.string(),
    over: v.string(),
    pay: v.any(),
  },
  handler: async (ctx, { memo, vault, beside, run, label, unless, over }) => {
    if ((await ctx.db.get("secrets", beside)) === null) throw new ConvexError({ code: "NO_ROW" });
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    if (row.label === unless) throw new ConvexError({ code: "LABELLED", label: unless });
    if ((row.label ?? "none") === over) await seated(ctx, vault, 0, 5_000, undefined);
    await ctx.db.insert("reads", { run, n: 0, body: label });
    await ctx.db.patch(memo, { label });
    return null;
  },
});

/**
 * Reads `vault`'s ledger rows, and once the read is refused, catches it and inserts a ledger row
 * of `vault`: the rows it read, or the error it caught and whether the insert after it ran.
 */
export const ledgersCaught = replicated.mutation({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    try {
      const rows = await ctx.db
        .query("ledgers")
        .withIndex("by_vault", (q) => q.eq("vault", vault))
        .collect();
      return String(rows.length);
    } catch (error) {
      await ctx.db.insert("ledgers", { vault, n: -1, pay: { owner: "", salary: 0 } });
      return `${String(error)} | inserted`;
    }
  },
});

/** How many ledger rows of `vault` a caught read's insert wrote (vaults:ledgersCaught). */
export const ledgerCaught = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) =>
    (
      await ctx.db
        .query("ledgers")
        .withIndex("by_vault", (q) => q.eq("vault", vault).eq("n", -1))
        .collect()
    ).length,
});

/** `count` ledger rows of `vault` numbered from `n`, no pad: their ids. */
export const ledgers = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), count: v.number() },
  handler: async (ctx, { vault, n, count }) => {
    const ids = [];
    for (let at = 0; at < count; at += 1)
      ids.push(await ctx.db.insert("ledgers", { vault, n: n + at, pay: { owner: "", salary: 0 } }));
    return ids;
  },
});

/** Ledger row `n` of `vault` beside a pad of `length`, naming `also` and `named`: its id. */
export const referenced = replicated.mutation({
  args: {
    vault: v.id("vaults"),
    n: v.number(),
    length: v.number(),
    also: v.array(v.id("vaults")),
    named: v.array(v.id("ledgers")),
  },
  handler: async (ctx, { vault, n, length, also, named }) =>
    await ctx.db.insert("ledgers", {
      vault,
      n,
      pay: { owner: "", salary: 0 },
      pad: "p".repeat(length),
      also,
      named,
    }),
});

/** The length of ledger row `ledger`'s pad, or null where no such row is held. */
export const ledgerHeld = replicated.query({
  args: { ledger: v.id("ledgers") },
  handler: async (ctx, { ledger }) => (await ctx.db.get(ledger))?.pad?.length ?? null,
});

/** Each of ledger row `ledger`'s revisions, newest first, {@link spelled}. */
export const ledgerRevisions = replicated.query({
  args: { ledger: v.id("ledgers") },
  handler: async (ctx, { ledger }) =>
    (await revisions("ledgers").list(ctx, ledger, { numItems: 10, cursor: null })).page.map(
      spelled,
    ),
});

/** `memo` of `vault` given `to` with no read of its row, by a member of `vault`. */
export const given = replicated.mutation({
  args: {
    vault: v.id("vaults"),
    memo: v.id("memos"),
    to: v.object({ label: v.optional(v.string()), pad: v.optional(v.string()) }),
  },
  handler: async (ctx, { vault, memo, to }) => {
    await member(ctx, vault);
    await ctx.db.patch(memo, to);
    return null;
  },
});

/** `memo` deleted, which only a member of its vault may. */
export const discard = replicated.mutation({
  args: { memo: v.id("memos") },
  handler: async (ctx, { memo }) => {
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    await ctx.db.delete(memo);
    return null;
  },
});

/** `beside` labelled by whether `memo` is there, `alone` where it is not: the label it wrote. */
export const noted = replicated.mutation({
  args: { memo: v.id("memos"), beside: v.id("memos") },
  handler: async (ctx, { memo, beside }) => {
    const row = await ctx.db.get(memo);
    const held = await ctx.db.get(beside);
    if (held === null) throw new ConvexError({ code: "NOT_FOUND", id: beside });
    await member(ctx, held.vault);
    const label = row === null ? "alone" : "together";
    await ctx.db.patch(beside, { label });
    return label;
  },
});

/** `memo`'s sealed text written, which only a member of its vault may, refused once the deployment
 * flagged `run`. */
export const rewriteFlagged = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults"), text: sealedMemo, run: v.string() },
  handler: async (ctx, { memo, vault, text, run }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    await member(ctx, vault);
    await ctx.db.patch(memo, { memo: text });
    return null;
  },
});

/** `memo` given a sealed note, aside and outline, which only a member of its vault may. */
export const annotate = replicated.mutation({
  args: {
    memo: v.id("memos"),
    vault: v.id("vaults"),
    note: sealedNote,
    aside: sealedAside,
    outline: sealedOutline,
  },
  handler: async (ctx, { memo, vault, ...given }) => {
    await member(ctx, vault);
    await ctx.db.patch(memo, given);
    return null;
  },
});

/** `memo`'s aside written and removed by one call, `how` in turn, or a memo `n` inserted with one
 * that is then removed; a memo moved into `vault` with its text and aside, then its aside removed.
 * The memo's id. */
export const churn = replicated.mutation({
  args: {
    memo: v.id("memos"),
    vault: v.id("vaults"),
    text: sealedMemo,
    aside: sealedAside,
    how: v.union(
      v.literal("write, remove"),
      v.literal("remove, write"),
      v.literal("insert, remove"),
      v.literal("move, remove"),
    ),
  },
  handler: async (ctx, { memo, vault, text, aside, how }) => {
    await member(ctx, vault);
    const gone = { aside: undefined };
    if (how === "insert, remove") {
      const made = await ctx.db.insert("memos", { vault, n: 9, memo: text, aside });
      await ctx.db.patch(made, gone);
      return made;
    }
    if (how === "move, remove")
      await ctx.db.patch(memo, { vault, memo: text, note: undefined, outline: undefined, aside });
    else if (how === "write, remove") await ctx.db.patch(memo, { aside });
    await ctx.db.patch(memo, gone);
    if (how === "remove, write") await ctx.db.patch(memo, { aside });
    return memo;
  },
});

/** `secret` moved into `vault`, its pay written again, which only a member of both vaults may. */
export const movePaid = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults"), pay: sealedPay },
  handler: async (ctx, { secret, vault, pay }) => {
    const row = await ctx.db.get(secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    await member(ctx, row.vault);
    await member(ctx, vault);
    await ctx.db.patch(secret, { vault, pay });
    return null;
  },
});

/** `memo` without its note, its aside, its outline or some of them, by a patch or, `whole`, by a
 * replace, refused once the deployment flagged `run`. */
export const bare = replicated.mutation({
  args: {
    memo: v.id("memos"),
    note: v.boolean(),
    aside: v.boolean(),
    outline: v.boolean(),
    whole: v.boolean(),
    run: v.string(),
  },
  handler: async (ctx, { memo, note, aside, outline, whole, run }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    const row = await ctx.db.get(memo);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    await member(ctx, row.vault);
    const gone = {
      ...(note && { note: undefined }),
      ...(aside && { aside: undefined }),
      ...(outline && { outline: undefined }),
    };
    if (whole) {
      const { _id, _creationTime, ...left } = row;
      await ctx.db.replace(memo, { ...left, ...gone });
    } else await ctx.db.patch(memo, gone);
    return null;
  },
});

/** `memo` without its note and aside, by the deployment's own code. */
export const pluck = replicated.internalMutation({
  args: { memo: v.id("memos") },
  handler: async (ctx, { memo }) => {
    await ctx.db.patch(memo, { note: undefined, aside: undefined });
    return null;
  },
});

/** `vault`'s memos, which only its member may list; each `view` of them is a page of its own. */
export const memos = replicated.query({
  args: { vault: v.id("vaults"), view: v.optional(v.number()) },
  handler: async (ctx, { vault }) => {
    await member(ctx, vault);
    return await ctx.db
      .query("memos")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect();
  },
});

/**
 * A sealed vault of `run` whose one member is its caller, and its secret paid `pay`: the `parked`
 * row's audience, created with its first sealed value as the notes demo's `spaces:create` creates a
 * space with its name (docs/spec/fields/sealed.yaml, Unkeyed).
 */
export const create = replicated.mutation({
  args: { run: v.string(), pay: sealedPay },
  handler: async (ctx, { run, pay }) => await created(ctx, run, pay),
});

/** {@link create}, refused once the deployment flagged `run`: the `authored` row's refused creation. */
export const createFlagged = replicated.mutation({
  args: { run: v.string(), pay: sealedPay },
  handler: async (ctx, { run, pay }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    return await created(ctx, run, pay);
  },
});

async function created(
  ctx: MutationCtx,
  run: string,
  pay: Infer<typeof sealedPay>,
): Promise<{ vault: GenericId<"vaults">; secret: GenericId<"secrets"> }> {
  const caller = await getAuthUserId(ctx);
  if (caller === null) throw new ConvexError({ code: "SIGNED_OUT" });
  const vault = await ctx.db.insert("vaults", { run, kind: "sealed" });
  await ctx.db.insert("vaultMembers", { vault, user: caller });
  const secret = await ctx.db.insert("secrets", { vault, n: 0, pay });
  return { vault, secret };
}

/** `secret`'s `n` written, its pay as it stood, refused once the deployment flagged `run`: a refused
 * write whose row holds another member's sealed value. */
export const renumber = replicated.mutation({
  args: { secret: v.id("secrets"), n: v.number(), run: v.string() },
  handler: async (ctx, { secret, n, run }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    await ctx.db.patch("secrets", secret, { n });
    return null;
  },
});

/** `vault` deleted, its secrets left: the `authored` row's space gone after a refused write. */
export const raze = replicated.mutation({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    await member(ctx, vault);
    await ctx.db.delete(vault);
    return null;
  },
});

/**
 * A sealed vault no device roots: the `borne` check's run no device made, whose member's device
 * carries its root with her membership's insert (docs/spec/sync/keys.yaml, Borne).
 */
export const open = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await ctx.db.insert("vaults", { run, kind: "sealed" }),
});

/** The `borne` check's run: the caller seated `seats` times in `vault`, a secret sealed to it where
 * `pay` is given, then `count` index ranges spent (docs/spec/runtime/limits/transactions.yaml,
 * Replay). */
export const seat = replicated.mutation({
  args: { vault: v.id("vaults"), seats: v.number(), count: v.number(), pay: v.optional(sealedPay) },
  handler: async (ctx, { vault, seats, count, pay }) => await seated(ctx, vault, seats, count, pay),
});

/** {@link seat} in a vault the call inserts, whose root its insert carries
 * (docs/spec/sync/keys.yaml, Borne). */
export const rooted = replicated.mutation({
  args: { seats: v.number(), count: v.number(), pay: v.optional(sealedPay) },
  handler: async (ctx, { seats, count, pay }) =>
    await seated(
      ctx,
      await ctx.db.insert("vaults", { run: "borne", kind: "sealed" }),
      seats,
      count,
      pay,
    ),
});

/** A secret of `vault` paid `pay`, the `ordered` check's first seal in a vault {@link rooted} rooted
 * (docs/spec/sync/keys.yaml, Withheld). */
export const entrust = replicated.mutation({
  args: { vault: v.id("vaults"), pay: sealedPay },
  handler: async (ctx, { vault, pay }) => await ctx.db.insert("secrets", { vault, n: 0, pay }),
});

/** {@link seat} once in `vault` by a nested call that throws, which its caller catches, then
 * `count` index ranges spent: a seat its push never carries (docs/spec/runtime/dispatch.yaml,
 * Foreseen; docs/spec/sync/keys.yaml, Borne). */
export const caught = replicated.mutation({
  args: { vault: v.id("vaults"), count: v.number() },
  handler: async (ctx, { vault, count }) => {
    try {
      await ctx.runMutation(makeFunctionReference<"mutation">("vaults:thrown"), { vault });
    } catch (error) {
      if (!String(error).includes("THROWN")) throw error;
    }
    return await seated(ctx, vault, 0, count, undefined);
  },
});

/** {@link caught}'s nested call: the caller seated in `vault`, then thrown. */
export const thrown = replicated.mutation({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    await seated(ctx, vault, 1, 0, undefined);
    throw new ConvexError({ code: "THROWN" });
  },
});

async function seated(
  ctx: MutationCtx,
  vault: GenericId<"vaults">,
  seats: number,
  count: number,
  pay: Infer<typeof sealedPay> | undefined,
): Promise<GenericId<"vaults">> {
  const caller = await getAuthUserId(ctx);
  if (caller === null) throw new ConvexError({ code: "SIGNED_OUT" });
  for (let at = 0; at < seats; at += 1)
    await ctx.db.insert("vaultMembers", { vault, user: caller });
  if (pay !== undefined) await ctx.db.insert("secrets", { vault, n: 0, pay });
  for (let at = 0; at < count; at += 1)
    await ctx.db
      .query("vaults")
      .withIndex("by_run", (q) => q.eq("run", `spend${at}`))
      .first();
  return vault;
}

/**
 * `secret`'s `n` set to 1 by a call whose plain `pad` comes near Convex's argument limit, its pay
 * sealed to `vault`: the `audiences` check's call, whose push hands its run the vault it read only
 * while its crossing's arguments still fit (docs/spec/fields/sealed.yaml, Rooted).
 */
export const padded = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults"), pay: sealedPay, pad: v.string() },
  handler: async (ctx, { secret }) => {
    await ctx.db.patch("secrets", secret, { n: 1 });
    return null;
  },
});

/** A pay sealed to the vault the call's argument `vault` names. */
const sealedTo = (vault: string) =>
  e.sealed(v.object({ owner: v.string(), salary: v.any() }), vault);

/** The secret of the vault made by `run` marked 1, by a call with a pay sealed to `vault` and one sealed
 * to `other`: the `resealed` check's, which a device lacking that vault throws at
 * (docs/spec/fields/sealed.yaml, Unkeyed). */
export const raise = replicated.mutation({
  args: {
    run: v.string(),
    vault: v.id("vaults"),
    pay: sealedPay,
    other: v.id("vaults"),
    rest: sealedTo("other"),
  },
  handler: async (ctx, { run }) => {
    const named = await ctx.db
      .query("vaults")
      .withIndex("by_run", (q) => q.eq("run", run))
      .unique();
    if (named === null) throw new ConvexError({ code: "NO_VAULT" });
    const secret = await ctx.db
      .query("secrets")
      .withIndex("by_vault", (q) => q.eq("vault", named._id))
      .unique();
    if (secret === null) throw new ConvexError({ code: "NO_SECRET" });
    await ctx.db.patch("secrets", secret._id, { n: 1 });
    return null;
  },
});

/**
 * Each of nine vaults' `pages` written, each vault named by an argument a sealed pay is sealed to:
 * the `audiences` check's call, which plain Convex runs reading each vault once, by its patch
 * (docs/spec/fields/log.yaml, Hold).
 */
export const nine = replicated.mutation({
  args: {
    v0: v.id("vaults"),
    v1: v.id("vaults"),
    v2: v.id("vaults"),
    v3: v.id("vaults"),
    v4: v.id("vaults"),
    v5: v.id("vaults"),
    v6: v.id("vaults"),
    v7: v.id("vaults"),
    v8: v.id("vaults"),
    p0: sealedTo("v0"),
    p1: sealedTo("v1"),
    p2: sealedTo("v2"),
    p3: sealedTo("v3"),
    p4: sealedTo("v4"),
    p5: sealedTo("v5"),
    p6: sealedTo("v6"),
    p7: sealedTo("v7"),
    p8: sealedTo("v8"),
  },
  handler: async (ctx, args) => {
    const vaults = [
      args.v0,
      args.v1,
      args.v2,
      args.v3,
      args.v4,
      args.v5,
      args.v6,
      args.v7,
      args.v8,
    ];
    for (const [n, vault] of vaults.entries())
      await ctx.db.patch("vaults", vault, { pages: [{ n }] });
    return null;
  },
});

/**
 * Each of nine vaults' `run` and `pages` written in one patch: plain Convex reads each vault once,
 * by its patch (docs/spec/fields/log.yaml, Hold).
 */
export const both = replicated.mutation({
  args: {
    v0: v.id("vaults"),
    v1: v.id("vaults"),
    v2: v.id("vaults"),
    v3: v.id("vaults"),
    v4: v.id("vaults"),
    v5: v.id("vaults"),
    v6: v.id("vaults"),
    v7: v.id("vaults"),
    v8: v.id("vaults"),
    size: v.number(),
  },
  handler: async (ctx, args) => {
    const vaults = [
      args.v0,
      args.v1,
      args.v2,
      args.v3,
      args.v4,
      args.v5,
      args.v6,
      args.v7,
      args.v8,
    ];
    for (const [n, vault] of vaults.entries())
      await ctx.db.patch("vaults", vault, {
        run: `both${n}${"b".repeat(args.size)}`,
        pages: [{ n }],
      });
    return null;
  },
});

/**
 * Each of `reads` and `after` read, then `vault`'s `field` written: `marks`, placed in no hold,
 * which a write of only collaborative fields reads no row of, so it lands after reads that leave
 * less of Convex's `bytesRead` than `vault` holds, or `pages`, held as chunks, whose push reads
 * the row as it writes it after the handler, both in one patch, or `pages` and `leaves`, two
 * held fields, in one patch, still one row of collaborative fields only, which no more reads the
 * row (runtime/limits/transactions.yaml, Replay;
 * fields/log.yaml, Hold; principles.NoLoss).
 */
export const heavy = replicated.mutation({
  args: {
    reads: v.array(v.id("vaults")),
    after: v.array(v.id("vaults")),
    vault: v.id("vaults"),
    field: v.union(v.literal("marks"), v.literal("pages"), v.literal("both"), v.literal("trees")),
    n: v.number(),
  },
  handler: async (ctx, { reads, after, vault, field, n }) => {
    for (const read of [...reads, ...after]) await ctx.db.get("vaults", read);
    await ctx.db.patch(
      "vaults",
      vault,
      field === "marks"
        ? { marks: [{ sub: [n] }] }
        : field === "pages"
          ? { pages: [{ n }] }
          : field === "both"
            ? { marks: [{ sub: [n] }], pages: [{ n }] }
            : { pages: [{ n }], leaves: [{ n }] },
    );
    return null;
  },
});

/**
 * Each of `reads` read, then `vault`'s `pages` written beside each of `after`'s plain `run`, a
 * second row whose plain write the push carries after its handler, which plain Convex reads once,
 * by its patch (runtime/limits/transactions.yaml, Replay; fields/log.yaml, Hold).
 */
export const second = replicated.mutation({
  args: {
    reads: v.array(v.id("vaults")),
    after: v.array(v.id("vaults")),
    vault: v.id("vaults"),
    n: v.number(),
  },
  handler: async (ctx, { reads, after, vault, n }) => {
    for (const read of reads) await ctx.db.get("vaults", read);
    await ctx.db.patch("vaults", vault, { pages: [{ n }] });
    for (const row of after) await ctx.db.patch("vaults", row, { run: `second${n}` });
    return null;
  },
});

/**
 * Each of `reads` and `after` read, then `vault`'s `pages` written beside a row of `size` it
 * inserts and patches, whose plain write the push carries after its handler, which plain Convex
 * reads once, by its patch (runtime/limits/transactions.yaml, Replay; fields/log.yaml, Inserted).
 */
export const born = replicated.mutation({
  args: {
    reads: v.array(v.id("vaults")),
    after: v.array(v.id("vaults")),
    vault: v.id("vaults"),
    n: v.number(),
    size: v.number(),
  },
  handler: async (ctx, { reads, after, vault, n, size }) => {
    for (const read of [...reads, ...after]) await ctx.db.get("vaults", read);
    await ctx.db.patch("vaults", vault, { pages: [{ n }] });
    const row = await ctx.db.insert("owned", { owner: "born", run: "b".repeat(size), n: 0 });
    await ctx.db.patch("owned", row, { n });
    return null;
  },
});

/**
 * A row of `run` inserted and patched, then read by two gets at once and by a query: each answers
 * the `_creationTime` Convex stamped (fields/log.yaml, Inserted).
 */
export const stamps = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const row = await ctx.db.insert("owned", { owner: "stamps", run, n: 0 });
    await ctx.db.patch("owned", row, { n: 1 });
    const [first, second] = await Promise.all([ctx.db.get("owned", row), ctx.db.get("owned", row)]);
    const queried = await ctx.db
      .query("owned")
      .withIndex("by_owner", (q) => q.eq("owner", "stamps").eq("run", run))
      .first();
    return [first, second, queried].map((each) => each?._creationTime ?? null);
  },
});

/** Whether the reader's store holds `n` in `vault`'s `marks` or `pages`, and a `run` starting with `run` where named: a call's write. */
/** The `borne` check's watch of a vault its caller seats herself in, which her device holds while
 * the watch stands (docs/spec/runtime/dispatch.yaml, Located). */
export const named = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => await ctx.db.get("vaults", vault),
});

/** `vault`'s memberships: the `moved` row's member sheet, held by the member who removes another,
 * so its own run deletes the row it reads (docs/spec/sync/keys.yaml, Removed). */
export const members = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) =>
    await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault))
      .collect(),
});

export const holds = replicated.query({
  args: { vault: v.id("vaults"), n: v.number(), run: v.optional(v.string()) },
  handler: async (ctx, { vault, n, run }) => {
    const row = await ctx.db.get("vaults", vault);
    return (
      (run === undefined || row?.run.startsWith(run) === true) &&
      ((row?.marks ?? []).some((mark) => mark.sub.includes(n)) ||
        (row?.pages ?? []).some((page) => page.n === n))
    );
  },
});

/**
 * Each of `reads` and `after` read, `flag`'s plain `run` written, so the record is mixed, then
 * `vault`'s `pages` written and, in a second patch, its plain `run` of `size`, whose read the push's one
 * write of the row stands for, so it lands where one read of the row fits (runtime/dispatch.yaml,
 * Foreseen; fields/log.yaml, Snapshot).
 */
export const later = replicated.mutation({
  args: {
    reads: v.array(v.id("vaults")),
    after: v.array(v.id("vaults")),
    vault: v.id("vaults"),
    flag: v.id("vaults"),
    n: v.number(),
    size: v.number(),
  },
  handler: async (ctx, { reads, after, vault, flag, n, size }) => {
    for (const read of [...reads, ...after]) await ctx.db.get("vaults", read);
    await ctx.db.patch("vaults", flag, { run: `flag${n}` });
    await ctx.db.patch("vaults", vault, { pages: [{ n }] });
    await ctx.db.patch("vaults", vault, { run: `later${n}${"l".repeat(size)}` });
    return null;
  },
});

/**
 * Where `first` or `owed` (`vault`'s plain `run` and `pages` written first), `other`'s `run`
 * patched and, before that patch is awaited, `other` read: the read is the patch's next call, so
 * it answers the patched row, which `vault`'s `run` records. Where `patched` or `replaced`, `other`
 * written with a value the handler changes before awaiting the write: the row keeps the value as
 * called, and where `getter` a value read from a getter once keeps that read. Where `inserted`, a fresh vault inserted and, before that insert is awaited, its run
 * queried by index: the query answers the inserted row (mutations/nested.yaml, Serial).
 */
export const serial = replicated.mutation({
  args: {
    vault: v.id("vaults"),
    other: v.id("vaults"),
    n: v.number(),
    kind: v.union(
      v.literal("first"),
      v.literal("owed"),
      v.literal("patched"),
      v.literal("replaced"),
      v.literal("inserted"),
      v.literal("getter"),
    ),
  },
  handler: async (ctx, { vault, other, n, kind }) => {
    if (kind === "patched" || kind === "replaced") {
      const held = await ctx.db.get("vaults", other);
      if (held === null) return null;
      const value = { run: `owned${n}`, kind: held.kind };
      const written =
        kind === "patched"
          ? ctx.db.patch("vaults", other, value)
          : ctx.db.replace("vaults", other, value);
      value.run = `spoiled${n}`;
      await written;
      return null;
    }
    if (kind === "getter") {
      const pages = [{ n }];
      let reads = 0;
      const value = {
        get pages() {
          reads += 1;
          return reads === 1 ? pages : undefined;
        },
      };
      const written = ctx.db.patch("vaults", other, value);
      pages[0] = { n: n * 21 };
      await written;
      const held = await ctx.db.get("vaults", other);
      await ctx.db.patch("vaults", vault, { run: `pages:${held?.pages?.[0]?.n ?? "none"}` });
      return null;
    }
    if (kind === "inserted") {
      const inserted = ctx.db.insert("vaults", { run: `fresh${n}`, kind: "open" });
      const seen = await ctx.db
        .query("vaults")
        .withIndex("by_run", (q) => q.eq("run", `fresh${n}`))
        .first();
      await inserted;
      await ctx.db.patch("vaults", vault, { run: `seen:${seen?.run ?? "none"}` });
      return null;
    }
    if (kind === "owed") await ctx.db.patch("vaults", vault, { run: `serial${n}`, pages: [{ n }] });
    const patched = ctx.db.patch("vaults", other, { run: `other${n}` });
    const seen = await ctx.db.get("vaults", other);
    await patched;
    await ctx.db.patch("vaults", vault, { run: `seen:${seen?.run ?? "none"}`, pages: [{ n }] });
    return null;
  },
});

/** Writes `vault`'s `pages` and throws: `retry` catches it and writes them again. */
export const spoilPages = replicated.internalMutation({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    await ctx.db.patch("vaults", vault, { pages: [{ n: -1 }] });
    throw new Error("spoiled");
  },
});

/** Writes `vault`'s plain `run` and throws: `retry` catches it where `plain`. */
export const spoilRun = replicated.internalMutation({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    await ctx.db.patch("vaults", vault, { run: "spoiled" });
    throw new Error("spoiled");
  },
});

/**
 * Each of `reads` read, a nested write of `vault`'s `pages`, or its plain `run` where `plain`, that
 * throws and is caught where `spoil`, each of `after` read, then the field written beside `flag`'s plain `run`: a write
 * rolled back keeps the read it made, as plain Convex's does (runtime/dispatch.yaml, Foreseen;
 * runtime/limits/transactions.yaml, Replay).
 */
export const retry = replicated.mutation({
  args: {
    reads: v.array(v.id("vaults")),
    after: v.array(v.id("vaults")),
    vault: v.id("vaults"),
    flag: v.id("vaults"),
    n: v.number(),
    spoil: v.boolean(),
    plain: v.optional(v.boolean()),
  },
  handler: async (ctx, { reads, after, vault, flag, n, spoil, plain }) => {
    for (const read of reads) await ctx.db.get("vaults", read);
    if (spoil) {
      try {
        await ctx.runMutation(
          makeFunctionReference<"mutation">(
            plain === true ? "vaults:spoilRun" : "vaults:spoilPages",
          ),
          { vault },
        );
      } catch (error) {
        if (!String(error).includes("spoiled")) throw error;
      }
    }
    for (const read of after) await ctx.db.get("vaults", read);
    await ctx.db.patch("vaults", vault, { pages: [{ n }] });
    await ctx.db.patch("vaults", flag, { run: `flag${n}` });
    return null;
  },
});

/** Whether the deployment flagged `run`: the flag is the deployment's alone (`notes:flag`). */
async function flagged(ctx: QueryCtx, run: string): Promise<boolean> {
  const flag = await ctx.db
    .query("flags")
    .withIndex("by_run", (q) => q.eq("run", run))
    .first();
  return flag !== null;
}

/**
 * `secret`'s pay set to `pay`, a sealed argument: the `parked` row's nested write, refused once
 * the deployment flagged `run`.
 */
export const repay = replicated.mutation({
  args: {
    secret: v.id("secrets"),
    vault: v.id("vaults"),
    run: v.string(),
    pay: sealedPay,
  },
  handler: async (ctx, { secret, run, pay }) => {
    if (await flagged(ctx, run)) throw new ConvexError({ code: "REFUSED", run });
    await ctx.db.patch("secrets", secret, { pay });
    return null;
  },
});

/** Throws, inside `ctx.open`, an error quoting its sealed `pay`: a `ConvexError` where `coded`, or a
 * plain `Error`; where `caught`, the handler catches it and writes it to a plain row of `run`. */
export const quoted = replicated.mutation({
  args: {
    vault: v.id("vaults"),
    run: v.string(),
    coded: v.boolean(),
    caught: v.boolean(),
    pay: sealedPay,
  },
  handler: async (ctx, { run, coded, caught, pay }) => {
    try {
      await ctx.open([pay], ([{ owner }]) => {
        if (coded) throw new ConvexError({ code: "QUOTED", said: owner });
        throw new Error(`quoted ${owner}`);
      });
    } catch (error) {
      if (!caught) throw error;
      await ctx.db.insert("reads", { run, n: 0, body: String(error) });
    }
    return null;
  },
});

/** Throws, inside `ctx.open`, an error quoting the sealed pay `secret` holds: a call with no sealed
 * argument whose run opens a sealed value. */
export const divulged = replicated.mutation({
  args: { secret: v.id("secrets") },
  handler: async (ctx, { secret }) => {
    const row = await ctx.db.get(secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    await ctx.open([row.pay], ([{ owner }]) => {
      throw new Error(`quoted ${owner}`);
    });
    return null;
  },
});
/** {@link repay} by a nested call, writing nothing itself. */
export const repayNested = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults"), run: v.string(), pay: sealedPay },
  handler: async (ctx, args) => {
    await ctx.runMutation(makeFunctionReference<"mutation">("vaults:repay"), args);
    return null;
  },
});

/** Moves `secret` into `vault`, its pay sealed again to `vault`'s members
 * (docs/spec/sync/peers.yaml, Departed). */
export const relocate = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults") },
  handler: async (ctx, { secret, vault }) => {
    await member(ctx, vault);
    await ctx.db.patch("secrets", secret, { vault });
    return null;
  },
});

/** `secret`'s `n` set and the row moved into `vault` and back, by a nested call of {@link relocate}
 * where `nested`; where `fresh`, a new secret holding its sealed bytes instead, which the run itself
 * writes (docs/spec/sync/keys.yaml, Resealed). */
export const ferry = replicated.mutation({
  args: {
    secret: v.id("secrets"),
    vault: v.id("vaults"),
    n: v.number(),
    kind: v.union(v.literal("straight"), v.literal("nested"), v.literal("fresh")),
  },
  handler: async (ctx, { secret, vault, n, kind }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", secret });
    await member(ctx, row.vault);
    const moved =
      kind === "fresh"
        ? await ctx.db.insert("secrets", { vault: row.vault, n, pay: row.pay })
        : secret;
    await ctx.db.patch("secrets", moved, { vault, n });
    if (kind === "nested")
      await ctx.runMutation(makeFunctionReference<"mutation">("vaults:relocate"), {
        secret: moved,
        vault: row.vault,
      });
    else await ctx.db.patch("secrets", moved, { vault: row.vault });
    return null;
  },
});

/** `count` secrets of `vault`, each paid the one sealed `pay`: the `moved` row's cost run, whose
 * sealed values all name one sender (docs/spec/sync/keys.yaml, Withheld). */
export const stock = replicated.mutation({
  args: { vault: v.id("vaults"), count: v.number(), pay: sealedPay },
  handler: async (ctx, { vault, count, pay }) => {
    for (let at = 0; at < count; at += 1) await ctx.db.insert("secrets", { vault, n: at, pay });
    return null;
  },
});

/** A new secret of `vault` paid `secret`'s sealed bytes as its device holds them, unopened: the
 * `handled` gate's resend whose value its device cannot seal again (docs/spec/sync/keys.yaml,
 * Resealed). */
export const copy = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults") },
  handler: async (ctx, { secret, vault }) => {
    const held = await ctx.db.get("secrets", secret);
    if (held === null) throw new ConvexError({ code: "NOT_FOUND", secret });
    return await ctx.db.insert("secrets", { vault, n: 8, pay: held.pay });
  },
});

/** `secret`'s revisions, newest first. */
export const history = replicated.query({
  args: { secret: v.id("secrets") },
  handler: async (ctx, { secret }) =>
    await revisions("secrets").list(ctx, secret, { numItems: 10, cursor: null }),
});

/** `secret`'s row: the `moved` row's read, which discloses the row a member then writes. */
export const secret = replicated.query({
  args: { secret: v.id("secrets") },
  handler: async (ctx, { secret }) => await ctx.db.get("secrets", secret),
});

/** `secret`'s pay. */
export const paid = replicated.query({
  args: { secret: v.id("secrets") },
  handler: async (ctx, { secret }) => (await ctx.db.get("secrets", secret))?.pay ?? null,
});

/**
 * The newest refused revision of each place, with that place, newest first
 * (docs/spec/mutations/revisions.yaml, Refused).
 */
export const called = replicated.query({
  args: {},
  handler: async (ctx) => {
    const cards = await revisions.refused.list(ctx, { numItems: 10, cursor: null });
    return { ...cards, page: cards.page.map(({ place, refusal }) => ({ ...refusal, place })) };
  },
});

/** How many places hold a refused write, none of its values read. */
export const refusedCount = replicated.query({
  args: {},
  handler: async (ctx) =>
    (await revisions.refused.list(ctx, { numItems: 10, cursor: null })).page.length,
});

/** Each refused write's code and what its author wrote, newest first: a secret as the document it
 * was, which its device opens (docs/spec/fields/sealed.yaml, Delivered), or a call's arguments. */
export const refusedPays = replicated.query({
  args: {},
  handler: async (ctx) => {
    const cards = await revisions.refused.list(ctx, { numItems: 10, cursor: null });
    return cards.page.flatMap(({ refusal }) => {
      if (!("rowId" in refusal)) {
        return [{ code: refusal.code, call: refusal.data, row: undefined }];
      }
      if (refusal.table !== "secrets") return [];
      const row = { ...refusal.value, _id: refusal.rowId };
      return [{ code: refusal.code, call: undefined, row }];
    });
  },
});

/** An upload URL for a file a vault's row seals. */
export const generateUploadUrl = replicated.mutation({
  args: {},
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});

/** Row `n` of `vault`'s files, naming `file`, which the device seals to the vault's members. */
export const file = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), file: attachment },
  handler: async (ctx, { vault, n, file }) =>
    await ctx.db.insert("sealedFiles", { vault, n, file }),
});

/** `file` in place of the one the file row `id` of `vault` seals, its other fields as they were. */
export const rename = replicated.mutation({
  args: { vault: v.id("vaults"), id: v.id("sealedFiles"), file: attachment },
  handler: async (ctx, { id, file }) => await ctx.db.patch(id, { file }),
});

/** The file row `id` deleted. */
export const unfile = replicated.mutation({
  args: { id: v.id("sealedFiles") },
  handler: async (ctx, { id }) => await ctx.db.delete(id),
});
/** The URL of the stored file `id`, read as a query watches it. */
export const link = replicated.query({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }) => await ctx.storage.getUrl(id),
});

/** Row `n` of `run`'s attachments, naming the stored file `file`, which binds its upload. */
export const attach = replicated.mutation({
  args: { run: v.string(), n: v.number(), file: v.id("_storage") },
  handler: async (ctx, { run, n, file }) => await ctx.db.insert("attachments", { run, n, file }),
});

/** What `getMetadata` and `getUrl` answer of the stored file `id`, as a mutation reads them. */
export const stat = replicated.mutation({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }) => ({
    metadata: await ctx.storage.getMetadata(id),
    url: await ctx.storage.getUrl(id),
  }),
});

/** The stored file `id` deleted (docs/spec/files/storage.yaml, Delete). */
export const unlink = replicated.mutation({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }) => await ctx.storage.delete(id),
});

/**
 * The URL of `vault`'s first file beside the rows of `run` below `n` 10: a run that reads a sealed
 * file's URL and rows besides (docs/spec/fields/sealed.yaml, Served).
 */
export const files = replicated.query({
  args: { vault: v.id("vaults"), run: v.string() },
  handler: async (ctx, { vault, run }) => {
    const first = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .first();
    const rows = await ctx.db
      .query("reads")
      .withIndex("by_run", (q) => q.eq("run", run).lt("n", 10))
      .collect();
    return { url: first?.file === undefined ? null : await ctx.storage.getUrl(first.file), rows };
  },
});

/**
 * `row`, a client's object, spread into memo `n` of `vault` by `how`: inserted with `text`, or over
 * `memo` patched or replaced, as an application spreads a client's object: the `forged` check's
 * call.
 */
export const spread = replicated.mutation({
  args: {
    vault: v.id("vaults"),
    n: v.number(),
    text: sealedMemo,
    how: v.string(),
    memo: v.optional(v.id("memos")),
    row: v.any(),
  },
  handler: async (ctx, { vault, n, text, how, memo, row }) => {
    await member(ctx, vault);
    const written = { vault, n, memo: text, ...row };
    if (how === "insert") return await ctx.db.insert("memos", written);
    if (memo === undefined) throw new ConvexError({ code: "NO_ROW", how });
    if (how === "replace") await ctx.db.replace(memo, written);
    else await ctx.db.patch(memo, { ...row });
    return memo;
  },
});

/** `vault`'s first sealed files, `count` of them or ten, their rows returned, so a member's device
 * downloads each (docs/spec/files/hosted.yaml, Rows). */
export const attached = replicated.query({
  args: { vault: v.id("vaults"), count: v.optional(v.number()) },
  handler: async (ctx, { vault, count }) =>
    await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .take(count ?? 10),
});

/** Each of `vault`'s file rows beside whether the URL of the file its `also` names is refused, each
 * read by this one run (docs/spec/fields/sealed.yaml, Served). */
export const refused = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    const rows = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect();
    const read = [];
    for (const row of rows)
      try {
        if (row.also !== undefined) await ctx.storage.getUrl(row.also);
        read.push({ row, refused: false });
      } catch {
        read.push({ row, refused: true });
      }
    return read;
  },
});

/** The URL of each of `vault`'s first sealed files, `count` of them or ten, every one read by this one run as a list of
 * attachments reads them; `caught`, a refused one is caught and answered `null`
 * (docs/spec/fields/sealed.yaml, Served). */
export const linked = replicated.query({
  args: { vault: v.id("vaults"), caught: v.boolean(), count: v.optional(v.number()) },
  handler: async (ctx, { vault, caught, count }) => {
    const rows = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .take(count ?? 10);
    const urls: Array<string | null> = [];
    for (const { file } of rows)
      try {
        urls.push(file === undefined ? null : await ctx.storage.getUrl(file));
      } catch (error) {
        if (!caught) throw error;
        urls.push(null);
      }
    return urls;
  },
});

/** `linked`'s list, each file's row whole beside its URL, a refused file caught: `null` in its URL's
 * place where `caught`, and otherwise an error of its own thrown, which the deployment's run, opening
 * no file, never throws. */
export const racked = replicated.query({
  args: {
    vault: v.id("vaults"),
    caught: v.optional(v.boolean()),
    count: v.optional(v.number()),
  },
  handler: async (ctx, { vault, caught, count }) => {
    const rows = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .take(count ?? 10);
    return await Promise.all(
      rows.map(async (row) => {
        try {
          return { row, url: row.file === undefined ? null : await ctx.storage.getUrl(row.file) };
        } catch {
          if (caught === true) return { row, url: null };
          throw new ConvexError({ code: "UNOPENED" });
        }
      }),
    );
  },
});

/** One page of `linked`'s list, a refused file caught and answered `null`. */
export const leafed = replicated.query({
  args: { vault: v.id("vaults"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { vault, paginationOpts }) => {
    const rows = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .paginate(paginationOpts);
    const page = await Promise.all(
      rows.page.map(async ({ file }) => {
        try {
          return file === undefined ? null : await ctx.storage.getUrl(file);
        } catch {
          return null;
        }
      }),
    );
    return { ...rows, page };
  },
});

/** `linked`'s list, each refused file's row returned in its URL's place, or quoted by an error, by a
 * branch the deployment's run never takes: it opens no file and so refuses none
 * (docs/spec/queries/watches.yaml, Unreturned). */
export const swapped = replicated.query({
  args: { vault: v.id("vaults"), thrown: v.boolean() },
  handler: async (ctx, { vault, thrown }) => {
    const rows = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .take(10);
    const files = [];
    for (const row of rows)
      try {
        files.push(row.file === undefined ? null : await ctx.storage.getUrl(row.file));
      } catch {
        if (thrown) throw new ConvexError(row);
        files.push(row);
      }
    return files;
  },
});

/** `linked`'s list, a refused file caught and answered `null`, any other error thrown, one of a file
 * still downloading among them (docs/spec/files/reads.yaml, Uninstalled). */
export const forgiven = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    const rows = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .take(10);
    const urls: Array<string | null> = [];
    for (const { file } of rows)
      try {
        urls.push(file === undefined ? null : await ctx.storage.getUrl(file));
      } catch (error) {
        if (!(error instanceof ConvexError && error.data.code === "EMBEDDED_SEALED")) throw error;
        urls.push(null);
      }
    return urls;
  },
});

export const experimental_reuseContext = true;
