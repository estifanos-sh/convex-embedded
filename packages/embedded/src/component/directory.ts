import { v } from "convex/values";

import { peerRefused } from "../lib/error";
import { Published } from "../lib/published";
import { ReplicaName } from "./replicaname";
import { Replicas } from "./sequenced/replicas";
import { Keyrings } from "./keyring";
import { Changes } from "./changes";
import { Changing } from "./changing";
import { homeValidator, listedValidator } from "./listed";
import { mutation, query } from "./server";
import type { Admitted, Homes, Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Published as Rule } from "../../../../docs/spec/sync/seal.yaml";

export const experimental_reuseContext = true;

/** {@link Members}, {@link Rule}, {@link Retired}, {@link Admitted} */
export const write = mutation({
  get args() {
    return {
      principal: v.string(),
      user: v.string(),
      key: v.string(),
      relay: v.optional(v.string()),
      replica: v.string(),
      published: v.bytes(),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { principal, user, key, relay, replica, published }) => {
    const name = Published.decode(new Uint8Array(published));
    if (name === undefined) throw peerRefused("A device's public is no public layout.");
    const writer = ReplicaName.held(replica).writer.hex;
    const retiredWriter = await ctx.db
      .query("retired")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .first();
    const retiredKey = await ctx.db
      .query("retired")
      .withIndex("by_key", (q) => q.eq("key", key))
      .first();
    if (retiredWriter !== null || retiredKey !== null)
      throw peerRefused("A retired replica, or a key one listed, holds no directory row.");
    for await (const account of ctx.db
      .query("accounts")
      .withIndex("by_user", (q) => q.eq("user", user))) {
      const seated = await ctx.db
        .query("seats")
        .withIndex("by_keyring_and_member", (q) =>
          q.eq("keyring", account.keyring).eq("member", key),
        )
        .first();
      if (seated?.joined === false)
        throw peerRefused("A device its account's log removed holds no directory row.");
    }
    const admission = await Replicas.row(ctx.db, writer);
    if (admission !== null && admission.identity !== principal)
      throw peerRefused("A directory row names a replica of another principal.");
    const changing = new Changing(ctx);
    for (const earlier of await ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect())
      if (earlier.key !== key) await changing.drop(earlier);
    const named = await ctx.db
      .query("published")
      .withIndex("by_principal_and_name", (q) => q.eq("principal", principal).eq("name", name))
      .unique();
    if (named !== null && named.key !== key)
      throw peerRefused("A device's public is another of its principal's keys' already.");
    const kept = await ctx.db
      .query("published")
      .withIndex("by_key", (q) => q.eq("key", key))
      .unique();
    const document = { key, principal, name, public: published };
    if (kept === null) await ctx.db.insert("published", document);
    else if (kept.name !== name || kept.principal !== principal)
      await ctx.db.replace("published", kept._id, document);
    const held = await ctx.db
      .query("directory")
      .withIndex("by_key", (q) => q.eq("key", key))
      .unique();
    if (held !== null && held.principal === principal) {
      if (held.relay !== relay || held.writer !== writer) {
        const changed = await changing.next(principal);
        await ctx.db.replace("directory", held._id, { ...held, relay, writer, changed });
      }
      return null;
    }
    const highest = await ctx.db
      .query("directory")
      .withIndex("by_principal", (q) => q.eq("principal", principal))
      .order("desc")
      .first();
    if (held !== null) await changing.leave(held);
    const changed = await changing.next(principal);
    await changing.relist(principal, key);
    const index = (highest?.index ?? 0n) + 1n;
    const row = { key, principal, index, relay, writer, changed };
    if (held === null) await ctx.db.insert("directory", row);
    else await ctx.db.replace("directory", held._id, row);
    return null;
  },
});

/** {@link Members} */
export const read = query({
  get args() {
    return { principal: v.string(), after: v.optional(v.int64()) };
  },
  get returns() {
    return v.object({
      rows: v.array(listedValidator()),
      gone: v.array(v.string()),
      through: v.int64(),
    });
  },
  handler: async (ctx, { principal, after }) => {
    const { rows, gone, through } = await new Changes(ctx).since(principal, after);
    return {
      rows: rows.map(({ key, index, relay }) =>
        relay === undefined ? { key, index } : { key, index, relay },
      ),
      gone: gone.map(({ key }) => key),
      through,
    };
  },
});

/** {@link Homes} */
export const homes = query({
  get args() {
    return { principal: v.string(), root: v.string(), keys: v.array(v.string()) };
  },
  get returns() {
    return v.array(homeValidator());
  },
  handler: async (ctx, { principal, root, keys }) =>
    (await Keyrings.open(ctx)).homes(principal, root, keys),
});

/** {@link Admitted} */
export const listed = query({
  get args() {
    return { key: v.string() };
  },
  get returns() {
    return v.boolean();
  },
  handler: async (ctx, { key }) =>
    (await ctx.db
      .query("directory")
      .withIndex("by_key", (q) => q.eq("key", key))
      .first()) !== null,
});
