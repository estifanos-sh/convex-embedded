import { v } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Meter } from "./meter";
import { query } from "./server";
import { Capabilities, capabilityValidator } from "./sequenced/capabilities";
import { Fields } from "./sequenced/fields";
import { Log } from "./sequenced/log";

// A sequenced field's disclosure and feed (protocol §2.3, §3.4): what a page answer mints for a
// field it read, and the canonical entries a device follows from there, each answer minting the
// capability of the seq it reaches.

/**
 * The capability of a field its caller's page discloses: the head's seq and `cap(I, F, seq)`.
 * The application calls it only from a page whose run read the field.
 */
export const disclose = query({
  args: { field: v.string(), identity: v.optional(v.string()) },
  returns: capabilityValidator,
  handler: async (ctx, { field, identity }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a disclosure of no field");
    return { seq: doc.seq, cap: (await Capabilities.open(ctx.db)).cap(identity, field, doc.seq) };
  },
});

/**
 * The canonical entries past `after`, at most `limit` of them: one answer page of the feed, read
 * under the capability of a seq at or past the log's floor, and answering the capability of the
 * newest seq it or that capability reaches, which the device keeps for its next read.
 */
export const feed = query({
  args: {
    field: v.string(),
    identity: v.optional(v.string()),
    after: v.number(),
    limit: v.number(),
    seq: v.number(),
    cap: v.optional(v.string()),
  },
  returns: v.object({
    entries: v.array(v.bytes()),
    seq: v.number(),
    capability: capabilityValidator,
  }),
  handler: async (ctx, { field, identity, after, limit, seq, cap }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a feed of no field");
    const capabilities = await Capabilities.open(ctx.db);
    capabilities.check(identity, field, seq, cap, doc.floor);
    const rows = await new Log(ctx.db, field).after(
      after,
      Math.min(limit, LIMITS.arrayItems),
      new Meter(ctx),
    );
    const reached = rows.at(-1)?.seq ?? after;
    const newest = Math.max(reached, seq);
    return {
      entries: rows.map((row) => row.entry),
      seq: reached,
      capability: { seq: newest, cap: capabilities.cap(identity, field, newest) },
    };
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
