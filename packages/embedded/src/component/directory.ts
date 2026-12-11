import { v } from "convex/values";

import { peerRefused } from "../lib/error";
import { Published } from "../lib/published";
import { Writer } from "../sequence/id";
import { Replicas } from "./sequenced/replicas";
import { Keyrings } from "./keyring";
import { homeValidator, listedValidator } from "./listed";
import { mutation, query } from "./server";
import type { Admitted, Homes, Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Retired } from "../../../../docs/spec/mutations/admission.yaml";
import type { Published as Rule, Requested } from "../../../../docs/spec/sync/seal.yaml";

export const experimental_reuseContext = true;

/**
 * {@link Members}, {@link Rule}: the row of the device key `key`, which the caller proved it holds under its live
 * token as `principal`; one row a device, so the replica's row under an earlier key goes, and a
 * row that already says this writes nothing. A key's first row of a principal takes the author
 * index one past the principal's highest, which it keeps while it is listed, so no two of a
 * principal's members share one. A replica retired, a key one listed, or a replica
 * bound to another principal holds none ({@link Retired}), nor a key its account's log removed
 * ({@link Admitted}).
 */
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
    const writer = Writer.replica(replica).hex;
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
      .query("keyrings")
      .withIndex("by_user", (q) => q.eq("user", user))) {
      const seated = await ctx.db
        .query("seats")
        .withIndex("by_keyring_and_member", (q) => q.eq("keyring", account._id).eq("member", key))
        .first();
      if (seated?.joined === false)
        throw peerRefused("A device its account's log removed holds no directory row.");
    }
    const admission = await Replicas.row(ctx.db, writer);
    if (admission !== null && admission.identity !== principal)
      throw peerRefused("A directory row names a replica of another principal.");
    for (const earlier of await ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect())
      if (earlier.key !== key) {
        await ctx.db.delete("directory", earlier._id);
        for (const gone of await ctx.db
          .query("published")
          .withIndex("by_key", (q) => q.eq("key", earlier.key))
          .collect())
          await ctx.db.delete("published", gone._id);
      }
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
      if (held.relay !== relay || held.writer !== writer)
        await ctx.db.replace("directory", held._id, { ...held, relay, writer });
      return null;
    }
    const highest = await ctx.db
      .query("directory")
      .withIndex("by_principal", (q) => q.eq("principal", principal))
      .order("desc")
      .first();
    const row = { key, principal, index: (highest?.index ?? 0n) + 1n, relay, writer };
    if (held === null) await ctx.db.insert("directory", row);
    else await ctx.db.replace("directory", held._id, row);
    return null;
  },
});

/** {@link Members}: the rows of `principal`'s devices, and no other principal's. */
export const read = query({
  get args() {
    return { principal: v.string() };
  },
  get returns() {
    return v.array(listedValidator());
  },
  handler: async (ctx, { principal }) =>
    (
      await ctx.db
        .query("directory")
        .withIndex("by_principal", (q) => q.eq("principal", principal))
        .collect()
    ).map(({ key, index, relay }) =>
      relay === undefined ? { key, index } : { key, index, relay },
    ),
});

/**
 * {@link Homes}: to a member of the audience `root`, the home relays of its co-members' listed
 * devices among `keys`, which the caller's verified logs named; an address alone, never trust.
 */
export const homes = query({
  get args() {
    return { principal: v.string(), root: v.string(), keys: v.array(v.string()) };
  },
  get returns() {
    return v.array(homeValidator());
  },
  handler: async (ctx, { principal, root, keys }) => new Keyrings(ctx).homes(principal, root, keys),
});

/** {@link Rule}, {@link Requested} */
export const published = query({
  get args() {
    return { principal: v.string(), name: v.string() };
  },
  get returns() {
    return v.union(v.object({ public: v.bytes() }), v.null());
  },
  handler: async (ctx, { principal, name }) => {
    const held = await ctx.db
      .query("published")
      .withIndex("by_principal_and_name", (q) => q.eq("principal", principal).eq("name", name))
      .unique();
    return held === null ? null : { public: held.public };
  },
});

/**
 * {@link Admitted}: whether any principal's directory lists `key`, one read of `by_key`; the
 * relay holds it as a subscription, so a key unlisted is cut off at the commit that unlists it.
 */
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
