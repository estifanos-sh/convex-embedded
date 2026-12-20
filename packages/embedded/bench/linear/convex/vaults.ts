import { getAuthUserId } from "@convex-dev/auth/server";
import { makeFunctionReference, paginationOptsValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { replicated, revisions } from "./_embedded/vaults";
import { attachment, memo, pay } from "./schema";

/** A vault of `run`, its caller its first member: sealed, or `open`, its pay plain. */
export const create = replicated.mutation({
  args: { run: v.string(), open: v.optional(v.boolean()) },
  handler: async (ctx, { run, open }) => {
    const user = await getAuthUserId(ctx);
    if (user === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    const vault = await ctx.db.insert("vaults", { run, kind: open === true ? "open" : "sealed" });
    await ctx.db.insert("vaultMembers", { vault, user });
    return vault;
  },
});

/** An open vault of `run` holding a secret of `pay` plain, then made sealed: the paired stage's
 * `nested`, which calls it from the deployment's own code. */
export const flipped = replicated.mutation({
  args: { run: v.string(), pay: v.object({ owner: v.string(), salary: v.number() }) },
  handler: async (ctx, { run, pay: held }) => {
    const vault = await ctx.db.insert("vaults", { run, kind: "open" });
    await ctx.db.insert("secrets", { vault, n: 1, pay: await ctx.open([], () => held) });
    await ctx.db.patch("vaults", vault, { kind: "sealed" });
    return null;
  },
});

/** An open vault of `run` whose caller is no member of it, the paired stage's `stray`. */
export const bare = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => await ctx.db.insert("vaults", { run, kind: "open" }),
});

/** Adds `user` to `vault`, which only a member may. */
export const add = replicated.mutation({
  args: { vault: v.id("vaults"), user: v.string() },
  handler: async (ctx, { vault, user }) => {
    const caller = await getAuthUserId(ctx);
    const member = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault).eq("user", caller ?? ""))
      .unique();
    if (member === null) throw new ConvexError({ code: "NOT_A_MEMBER" });
    await ctx.db.insert("vaultMembers", { vault, user });
  },
});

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

/**
 * Deletes `vault`, which only a member may, as the notes demo's `spaces:remove` deletes a space:
 * its membership rows and the vault row in this call, its rows by the `sweep` it schedules.
 */
export const drop = replicated.mutation({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    const caller = await getAuthUserId(ctx);
    const rows = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault))
      .collect();
    if (!rows.some((row) => row.user === caller)) throw new ConvexError({ code: "NOT_A_MEMBER" });
    for (const row of rows) await ctx.db.delete(row._id);
    await ctx.db.delete("vaults", vault);
    await ctx.scheduler.runAfter(0, makeFunctionReference<"mutation">("vaults:sweep"), { vault });
    return null;
  },
});

/** The rows of a dropped `vault`. */
export const sweep = replicated.internalMutation({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    for await (const row of ctx.db
      .query("secrets")
      .withIndex("by_vault", (q) => q.eq("vault", vault)))
      await ctx.db.delete(row._id);
    return null;
  },
});

/**
 * Adds `user` to `vault` after reading the vault `other`, an argument naming a row the device need
 * not hold: a run the deployment would decide, which inserts a membership and so refuses
 * EMBEDDED_UNHELD (docs/spec/sync/keys.yaml, Added).
 */
export const addAfterRead = replicated.mutation({
  args: { vault: v.id("vaults"), user: v.string(), other: v.id("vaults") },
  handler: async (ctx, { vault, user, other }) => {
    await ctx.db.get(other);
    await ctx.db.insert("vaultMembers", { vault, user });
  },
});

/** Marks `member` seen: a write to a membership row, which adds nobody. */
export const touch = replicated.mutation({
  args: { member: v.id("vaultMembers") },
  handler: async (ctx, { member }) => {
    await ctx.db.patch(member, { seen: true });
  },
});

/** Hands `member`'s membership row to `user`: a move, which takes its first user out of the vault. */
export const hand = replicated.mutation({
  args: { member: v.id("vaultMembers"), user: v.string() },
  handler: async (ctx, { member, user }) => {
    await ctx.db.patch(member, { user });
  },
});

/**
 * The deployment's own insert of a membership row through the replicated builders, which no
 * member's device wrote: refused `EMBEDDED_UNHELD`, writing nothing (docs/spec/sync/keys.yaml,
 * Added).
 */
export const forge = replicated.mutation({
  args: { vault: v.id("vaults"), user: v.string() },
  handler: async (ctx, { vault, user }) => {
    await ctx.db.insert("vaultMembers", { vault, user });
  },
});

/** The membership rows of `vault`, which a device that lists them is delivered. */
export const members = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) =>
    await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault))
      .collect(),
});

/**
 * Writes row `n` of `vault`, its pay sealed to the vault's members. With `checked`, reads the
 * caller's membership and the vault row first, throwing `NOT_FOUND` if either is absent, as
 * `spaces:seal` reads the rows `spaces:create` inserted.
 */
export const write = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), pay, checked: v.optional(v.boolean()) },
  handler: async (ctx, { vault, n, pay, checked }) => {
    if (checked === true) {
      const caller = await getAuthUserId(ctx);
      const member = await ctx.db
        .query("vaultMembers")
        .withIndex("by_vault_and_user", (q) => q.eq("vault", vault).eq("user", caller ?? ""))
        .unique();
      if (member === null) throw new ConvexError({ code: "NOT_FOUND", id: vault });
      if ((await ctx.db.get("vaults", vault)) === null)
        throw new ConvexError({ code: "NOT_FOUND", id: vault });
    }
    return await ctx.db.insert("secrets", { vault, n, pay });
  },
});

/**
 * A sealed vault of `run`, its caller its first member and its row 1 holding `pay`: one call, the
 * pay sealed at the commit to the vault the call creates (docs/spec/fields/sealed.yaml, Call).
 * With `once`, throws `TAKEN` where a vault of `run` exists.
 */
export const found = replicated.mutation({
  args: { run: v.string(), pay, once: v.optional(v.boolean()) },
  handler: async (ctx, { run, pay, once }) => {
    const user = await getAuthUserId(ctx);
    if (user === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    if (
      once === true &&
      (await ctx.db
        .query("vaults")
        .withIndex("by_run", (q) => q.eq("run", run))
        .first()) !== null
    )
      throw new ConvexError({ code: "TAKEN", run });
    const vault = await ctx.db.insert("vaults", { run, kind: "sealed" });
    await ctx.db.insert("vaultMembers", { vault, user });
    await ctx.db.insert("secrets", { vault, n: 1, pay });
    return vault;
  },
});

/**
 * A sealed vault of `run` whose members are its caller and `user`, its row 1 holding `pay`: one
 * call, the pay sealed at the commit to both (docs/spec/fields/sealed.yaml, Call).
 */
export const share = replicated.mutation({
  args: { run: v.string(), user: v.string(), pay },
  handler: async (ctx, { run, user: other, pay }) => {
    const user = await getAuthUserId(ctx);
    if (user === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    const vault = await ctx.db.insert("vaults", { run, kind: "sealed" });
    await ctx.db.insert("vaultMembers", { vault, user });
    await ctx.db.insert("vaultMembers", { vault, user: other });
    await ctx.db.insert("secrets", { vault, n: 1, pay });
    return vault;
  },
});

/** Row `n` of `vault`'s memos, holding `memo`. */
export const note = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), memo },
  handler: async (ctx, { vault, n, memo }) => await ctx.db.insert("memos", { vault, n, memo }),
});

/** `memo`'s text set to `text`: a collaborative write in an open vault, one envelope in a sealed one. */
export const annotate = replicated.mutation({
  args: { memo: v.id("memos"), vault: v.id("vaults"), text: memo },
  handler: async (ctx, { memo, text }) => {
    await ctx.db.patch("memos", memo, { memo: text });
    return null;
  },
});

/** `memo` replaced whole, its text `text`: one envelope in a sealed vault. */
export const rewrite = replicated.mutation({
  args: { memo: v.id("memos"), text: memo },
  handler: async (ctx, { memo, text }) => {
    const held = await ctx.db.get("memos", memo);
    if (held === null) throw new ConvexError({ code: "NOT_FOUND" });
    await ctx.db.replace("memos", memo, { vault: held.vault, n: held.n, memo: text });
    return null;
  },
});

/** A savepoint of `memo` as it stands: its revision id. */
export const keep = replicated.mutation({
  args: { memo: v.id("memos") },
  handler: async (ctx, { memo }) => (await revisions("memos").create(ctx, memo)).revId,
});

/** `memo` written back to its revision `revId`. */
export const revert = replicated.mutation({
  args: { memo: v.id("memos"), revId: v.string() },
  handler: async (ctx, { memo, revId }) => {
    await revisions("memos").restore(ctx, memo, revId);
    return null;
  },
});

/**
 * Row `n` of `vault`'s memos, its text computed through `ctx.open` over `text`, as the notes demo's
 * `pages:create` titles a page: in a sealed vault the deployment inserts the marker of the device's
 * result, which the push's sealed image replaces (docs/spec/fields/sealed.yaml, Opened, Image).
 */
export const titled = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), text: memo },
  handler: async (ctx, { vault, n, text }) => {
    const opened = await ctx.open([text], ([typed]) => typed);
    return await ctx.db.insert("memos", { vault, n, memo: opened });
  },
});

/** `memo`'s text set to `text` through `ctx.open` over the text it holds, as `pages:editTitle` does. */
export const retitled = replicated.mutation({
  args: { memo: v.id("memos"), text: memo },
  handler: async (ctx, { memo, text }) => {
    const held = await ctx.db.get("memos", memo);
    if (held === null) throw new ConvexError({ code: "NOT_FOUND", id: memo });
    const opened = await ctx.open([held.memo, text], ([, typed]) => typed);
    await ctx.db.patch("memos", memo, { memo: opened });
    return null;
  },
});

/** Every memo of `vault` in `n` order. */
export const memos = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) =>
    await ctx.db
      .query("memos")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect(),
});

/** Moves `secret` into `vault`, writing its `vault` alone: its device seals the pay again to that
 * vault's members (docs/spec/sync/peers.yaml, Departed). */
export const relocate = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults") },
  handler: async (ctx, { secret, vault }) => {
    await ctx.db.patch("secrets", secret, { vault });
    return null;
  },
});

/** Raises `secret`'s salary by `by`, computed over its sealed pay on the device: one call. */
export const raise = replicated.mutation({
  args: { secret: v.id("secrets"), by: v.number() },
  handler: async (ctx, { secret, by }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    const pay = await ctx.open([row.pay], ([held]) => ({ ...held, salary: held.salary + by }));
    await ctx.db.patch("secrets", secret, { pay });
    return null;
  },
});

/** Adds the salary of `pay`, a sealed argument, to `secret`'s sealed pay on the device: one call. */
export const topUp = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults"), pay },
  handler: async (ctx, { secret, pay: given }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    const pay = await ctx.open([row.pay, given], ([held, added]) => ({
      ...held,
      salary: held.salary + added.salary,
    }));
    await ctx.db.patch("secrets", secret, { pay });
    return null;
  },
});

/**
 * A bonus, sealed as an argument whose validator sits at no table field, as a Convex argument's
 * need not (docs/spec/fields/sealed.yaml, Call, Bound).
 */
const bonus = e.sealed(v.number(), "vault");

/** Adds `bonus` to `secret`'s sealed salary on the device: one call. */
export const reward = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults"), bonus },
  handler: async (ctx, { secret, bonus: given }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    const pay = await ctx.open([row.pay, given], ([held, added]) => ({
      ...held,
      salary: held.salary + added,
    }));
    await ctx.db.patch("secrets", secret, { pay });
    return null;
  },
});

/**
 * `reward` under an export whose path, `vaults:` and its 59-byte name, passes Convex's longest
 * identifier while each component stays within it, as Convex admits (docs/spec/fields/sealed.yaml,
 * Bound).
 */
export const rewardUnderAFunctionPathPastConvexsLongestIdentifierOfBytes = replicated.mutation({
  args: { secret: v.id("secrets"), vault: v.id("vaults"), bonus },
  handler: async (ctx, { secret, bonus: given }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    const pay = await ctx.open([row.pay, given], ([held, added]) => ({
      ...held,
      salary: held.salary + added,
    }));
    await ctx.db.patch("secrets", secret, { pay });
    return null;
  },
});

/**
 * A new row `n` of `secret`'s vault, its pay `secret`'s raised by `by`, computed over the sealed
 * pay on the device: one call whose after-image names the row it inserts
 * (docs/spec/fields/sealed.yaml, Image), as the notes demo's `blocks:split` inserts its tail.
 */
export const sprout = replicated.mutation({
  args: { secret: v.id("secrets"), n: v.number(), by: v.number() },
  handler: async (ctx, { secret, n, by }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    const pay = await ctx.open([row.pay], ([held]) => ({ ...held, salary: held.salary + by }));
    return await ctx.db.insert("secrets", { vault: row.vault, n, pay });
  },
});

const entry = makeFunctionReference<
  "mutation",
  { vault: string; n: number; pay: { owner: string; salary: number } }
>("vaults:ledger");

/**
 * Row `n` of `vault`'s ledger, inserted by a nested `ledger` call the handler leaves un-awaited,
 * which runs before the run decides its writes (docs/spec/mutations/nested.yaml, Serial).
 */
export const float = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number() },
  handler: async (ctx, { vault, n }) => {
    void ctx.runMutation(entry, { vault, n, pay: { owner: "code", salary: n } });
    return null;
  },
});

/**
 * `sprout`'s row `n`, then row `m` of the vault's ledger by a nested call left un-awaited: one
 * record holding a sealed after-image and an insert its run settles last
 * (docs/spec/mutations/nested.yaml, Serial; docs/spec/fields/sealed.yaml, Image).
 */
export const sprawl = replicated.mutation({
  args: { secret: v.id("secrets"), n: v.number(), m: v.number() },
  handler: async (ctx, { secret, n, m }) => {
    const row = await ctx.db.get("secrets", secret);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: secret });
    const pay = await ctx.open([row.pay], ([held]) => ({ ...held, salary: held.salary + 1 }));
    await ctx.db.insert("secrets", { vault: row.vault, n, pay });
    void ctx.runMutation(entry, { vault: row.vault, n: m, pay: { owner: "code", salary: m } });
    return null;
  },
});

/** The ledger row `id`. */
export const entryOf = replicated.query({
  args: { id: v.id("ledgers") },
  handler: async (ctx, { id }) => await ctx.db.get("ledgers", id),
});

/** Every ledger row of `vault` in `n` order. */
export const ledgers = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) =>
    await ctx.db
      .query("ledgers")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect(),
});

/**
 * Row `n` of `vault`, its pay a value the handler makes: a `ctx.open` with no inputs, plain on
 * each side, so a keyed vault refuses it (docs/spec/fields/sealed.yaml, Opened, Audience).
 */
export const stamp = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number() },
  handler: async (ctx, { vault, n }) => {
    const pay = await ctx.open([], () => ({ owner: "code", salary: n }));
    return await ctx.db.insert("secrets", { vault, n, pay });
  },
});

/**
 * `pay`, a sealed argument naming no audience argument, written to `open`'s row and, raised, to
 * `secret`'s: sealed to the audience of the row its run wrote it to (docs/spec/fields/sealed.yaml,
 * Call, Opened).
 */
export const spread = replicated.mutation({
  args: { secret: v.id("secrets"), open: v.id("secrets"), pay },
  handler: async (ctx, { secret, open, pay: given }) => {
    await ctx.db.patch("secrets", open, { pay: given });
    const raised = await ctx.open([given], ([held]) => ({ ...held, salary: held.salary + 1 }));
    await ctx.db.patch("secrets", secret, { pay: raised });
    return null;
  },
});

/**
 * A sealed vault of `run` and its row 1, its pay a plain value the handler writes: refused in the
 * keyed vault the same run inserts (docs/spec/fields/sealed.yaml, Audience, Image).
 */
export const foundPlain = replicated.mutation({
  args: { run: v.string(), plain: v.any() },
  handler: async (ctx, { run, plain }) => {
    const user = await getAuthUserId(ctx);
    if (user === null) throw new ConvexError({ code: "NOT_SIGNED_IN" });
    const vault = await ctx.db.insert("vaults", { run, kind: "sealed" });
    await ctx.db.insert("vaultMembers", { vault, user });
    await ctx.db.insert("secrets", { vault, n: 1, pay: plain });
    return vault;
  },
});

/** The control of `write`: the same pay, plain. */
export const ledger = replicated.mutation({
  args: {
    vault: v.id("vaults"),
    n: v.number(),
    pay: v.object({ owner: v.string(), salary: v.number() }),
  },
  handler: async (ctx, { vault, n, pay }) => await ctx.db.insert("ledgers", { vault, n, pay }),
});

/** Every row of `vault` in `n` order. */
export const list = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) =>
    await ctx.db
      .query("secrets")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect(),
});

/** Every row of `vault` in `n` order, to a member alone, as the notes demo's `pages` queries
 * check their caller's membership: a deleted vault's read fails. */
export const mine = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    const caller = await getAuthUserId(ctx);
    const member = await ctx.db
      .query("vaultMembers")
      .withIndex("by_vault_and_user", (q) => q.eq("vault", vault).eq("user", caller ?? ""))
      .unique();
    if (member === null) throw new ConvexError({ code: "NOT_A_MEMBER" });
    return await ctx.db
      .query("secrets")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect();
  },
});

/** The rows of `vault` in `n` order, a page at a time. */
export const page = replicated.query({
  args: { vault: v.id("vaults"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { vault, paginationOpts }) =>
    await ctx.db
      .query("secrets")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .paginate(paginationOpts),
});

/** The vault `vault`, which a member's device holds before it writes into it. */
export const vault = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => await ctx.db.get("vaults", vault),
});

/** A node `n` planted last at the top of `vault`'s tree. */
export const plant = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number() },
  handler: async (ctx, { vault, n }) => {
    const row = await ctx.db.get("vaults", vault);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: vault });
    await ctx.db.patch("vaults", vault, { pages: [...(row.pages ?? []), { n }] });
    return null;
  },
});

/** `vault`'s tree with node `n` moved first, its `_id` kept. */
export const move = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number() },
  handler: async (ctx, { vault, n }) => {
    const row = await ctx.db.get("vaults", vault);
    if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: vault });
    const pages = row.pages ?? [];
    const node = pages.find((each) => each.n === n);
    if (node === undefined) throw new ConvexError({ code: "NOT_FOUND", n });
    await ctx.db.patch("vaults", vault, {
      pages: [node, ...pages.filter((each) => each !== node)],
    });
    return null;
  },
});

/** The vault of `run`, by its hosted id. */
export const named = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("vaults")
        .withIndex("by_run", (q) => q.eq("run", run))
        .first()
    )?._id ?? null,
});

/** A local upload URL, whose file a call names next. */
export const uploadUrl = replicated.mutation({
  args: {},
  handler: async (ctx) => await ctx.storage.generateUploadUrl(),
});

/** Row `n` of `vault`, naming `file`, whose bytes the call seals to the vault's members. */
export const attach = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), file: attachment },
  handler: async (ctx, { vault, n, file }) =>
    await ctx.db.insert("sealedFiles", { vault, n, file }),
});

/**
 * Rows `n` and `n + 1` of `vault`, naming `first` and `second`: two sealed files of one call, each
 * checked before either is sealed (docs/spec/fields/sealed.yaml, Attached).
 */
export const attachTwo = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), first: attachment, second: attachment },
  handler: async (ctx, { vault, n, first, second }) => {
    await ctx.db.insert("sealedFiles", { vault, n, file: first });
    await ctx.db.insert("sealedFiles", { vault, n: n + 1, file: second });
    return null;
  },
});

/**
 * Row `n` of `vault`, naming `file` in its sealed file field from a plain argument: a keyed vault
 * refuses a plain file there (docs/spec/fields/sealed.yaml, Audience, Attached).
 */
export const attachPlain = replicated.mutation({
  args: { vault: v.id("vaults"), n: v.number(), file: v.id("_storage") },
  handler: async (ctx, { vault, n, file }) =>
    await ctx.db.insert("sealedFiles", { vault, n, file }),
});

/** Every file row of `vault`, with its URL and what `_storage` holds of it. */
export const files = replicated.query({
  args: { vault: v.id("vaults") },
  handler: async (ctx, { vault }) => {
    const rows = await ctx.db
      .query("sealedFiles")
      .withIndex("by_vault", (q) => q.eq("vault", vault))
      .collect();
    return await Promise.all(
      rows.map(async (row) => {
        const stored = await ctx.db.system.get("_storage", row.file);
        return {
          ...row,
          url: await ctx.storage.getUrl(row.file),
          size: stored?.size ?? null,
          contentType: stored?.contentType ?? null,
        };
      }),
    );
  },
});

/** The origin and code of every revision of vault `id`, newest first, as its device holds them. */
export const revised = replicated.query({
  args: { id: v.id("vaults") },
  handler: async (ctx, { id }) => {
    const listed = await revisions("vaults").list(ctx, id, { numItems: 16, cursor: null });
    return listed.page.map(({ origin, code }) => ({ origin, code: code ?? null }));
  },
});
