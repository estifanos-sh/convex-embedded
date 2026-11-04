import { ConvexError, v } from "convex/values";

import { Row } from "../sequence/fold/row";
import { Writer } from "../sequence/id";
import { mutation, query } from "./server";
import { Stamp } from "./stamp";
import {
  answerValidator,
  cursorValidator,
  feedValidator,
  type Committed,
  effectsValidator,
  epochValidator,
  settledValidator,
} from "./sequenced/answers";
import { Bytes } from "./sequenced/bytes";
import { Capabilities } from "./sequenced/capabilities";
import { envelopeValidator } from "./sequenced/claim";
import { type Cut, cutValidator } from "./sequenced/cut";
import { Field, STATE_SCALARS } from "./sequenced/field";
import { Insertions } from "./sequenced/insertions";
import { Lineage } from "./sequenced/lineage";
import { Log } from "./sequenced/log";
import { Replicas } from "./sequenced/replicas";
import { Secret } from "./sequenced/secret";
import { View } from "./sequenced/view";
import { stamp, Writing } from "./sequenced/writing";
import type {
  Control,
  Feed,
  Fence,
  Hosted,
  Idle,
  Seeded,
  Slice,
  Wedged,
} from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Carried } from "../../../../docs/spec/fields/lineage.yaml";
import type { Admitted } from "../../../../docs/spec/mutations/replay.yaml";

const rowValidator = v.object({ table: v.string(), rowId: v.string() });

const writeValidator = v.object({
  field: v.string(),
  kind: v.any(),
  started: v.boolean(),
  at: v.optional(v.number()),
  compile: v.optional(v.object({ head: v.optional(v.any()), written: v.optional(v.any()) })),
  refused: v.optional(v.literal(true)),
});

export const view = query({
  args: { field: v.string(), kind: v.any(), after: v.bytes(), own: v.array(v.bytes()) },
  returns: v.object({ started: v.boolean(), cuts: v.array(cutValidator), full: v.boolean() }),
  handler: async (ctx, { field, kind, after, own }) => {
    const held = await Field.open(ctx.db, field, kind);
    const rows = own.map((row) => Row.decode(Bytes.of(row)));
    return {
      started: held.root !== null,
      cuts: await held.view(View.decode(after), rows),
      full: held.scalars > STATE_SCALARS,
    };
  },
});

/** {@link Admitted}, {@link Fence} */
export const push = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    root: v.string(),
    envelope: envelopeValidator,
    clock: v.number(),
    minted: v.number(),
    rows: v.array(v.bytes()),
    acked: v.number(),
    epoch: epochValidator,
    outcome: settledValidator,
    effects: v.optional(effectsValidator),
    inserted: v.array(
      v.object({ table: v.string(), id: v.string(), ordinal: v.number(), lineage: v.string() }),
    ),
    seq: v.number(),
    fields: v.array(writeValidator),
    rendering: v.boolean(),
    fence: v.array(rowValidator),
    bump: v.array(rowValidator),
  },
  returns: v.object({
    ...answerValidator.fields,
    rendered: v.array(v.object({ field: v.string(), cuts: v.array(cutValidator) })),
  }),
  handler: async (ctx, args) => {
    const replicas = await Replicas.open(ctx, args);
    if (replicas.answer() !== undefined) throw Replicas.unadmitted();
    const counter = args.envelope.mutationId;
    const dot = counter + 1;
    await new Insertions(ctx.db).insert(args.inserted, counter, args.root);
    const now = stamp(ctx.meta.getSnapshotTs());
    const writing = new Writing(ctx.db, now);
    const writer = new Writer(Bytes.of(args.writer));
    const committed: Committed[] = [];
    const rendered: { field: string; cuts: Cut[] }[] = [];
    const admitted = (at: number): Row => {
      const bytes = args.rows[at];
      if (bytes === undefined)
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: "a record's write names a row it does not carry",
        });
      return Writing.admit(bytes, writer, dot, args.clock, args.minted, now);
    };
    for (const row of args.fence) await writing.fence(row);
    for (const row of args.bump) await writing.bump(row);
    for (const { compile, at, refused, ...named } of args.fields) {
      if (compile !== undefined) {
        const row = await writing.head(
          named,
          compile.head,
          compile.written,
          [writer, dot],
          args.seq,
        );
        committed.push({ field: named.field, row: Bytes.buffer(row.encode()) });
      } else if (at === undefined)
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: "a record's write names neither a row nor a value",
        });
      else if (refused === true)
        committed.push(await writing.refuse(named, admitted(at), args.seq));
      else if (args.rendering)
        rendered.push({
          field: named.field,
          cuts: await writing.render(named, admitted(at), args.seq),
        });
      else await writing.defer(named, admitted(at), args.seq);
    }
    const answered = await replicas.settle(args.outcome, args.effects, undefined, committed);
    return { ...answered, stamp: now, rendered };
  },
});

/** {@link Hosted} */
export const hosted = mutation({
  args: {
    writes: v.array(
      v.object({
        field: v.string(),
        kind: v.any(),
        head: v.optional(v.any()),
        written: v.optional(v.any()),
      }),
    ),
    bump: v.array(rowValidator),
  },
  returns: v.null(),
  handler: async (ctx, { writes, bump }) => {
    await Stamp.admit(ctx);
    await Secret.open(ctx.db);
    const writing = new Writing(ctx.db, stamp(ctx.meta.getSnapshotTs()));
    for (const row of bump) await writing.bump(row);
    for (const { field, kind, head, written } of writes)
      await writing.hosted({ field, kind, started: false }, head, written);
    return null;
  },
});

/** {@link Seeded} */
export const seed = mutation({
  args: {
    writes: v.array(v.object({ field: v.string(), kind: v.any(), value: v.optional(v.any()) })),
  },
  returns: v.null(),
  handler: async (ctx, { writes }) => {
    await Stamp.admit(ctx);
    await Secret.open(ctx.db);
    const writing = new Writing(ctx.db, stamp(ctx.meta.getSnapshotTs()));
    for (const { field, kind, value } of writes) {
      const held = await Field.open(ctx.db, field, kind);
      if (held.root !== null) continue;
      await writing.hosted({ field, kind, started: false }, undefined, value);
    }
    return null;
  },
});

/** {@link Control} */
export const control = query({
  args: { field: v.string() },
  returns: v.union(v.null(), v.object({ term: v.number(), job: v.optional(v.string()) })),
  handler: async (ctx, { field }) => {
    const held = await ctx.db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    return held === null
      ? null
      : { term: held.term, ...(held.job === undefined ? {} : { job: held.job }) };
  },
});

const controlled = (ctx: { db: Parameters<typeof Field.open>[0] }, field: string) =>
  ctx.db
    .query("fieldControl")
    .withIndex("by_field", (q) => q.eq("field", field))
    .unique();

/** {@link Slice}, {@link Idle} */
export const fold = mutation({
  args: { field: v.string(), kind: v.any() },
  returns: v.object({ cuts: v.array(cutValidator), more: v.boolean(), term: v.number() }),
  handler: async (ctx, { field, kind }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return { cuts: [], more: false, term: 0 };
    const held = await controlled(ctx, field);
    if (held === null) return { cuts: [], more: false, term: 0 };
    const snapshot = ctx.meta.getSnapshotTs();
    const opened = await Field.open(ctx.db, field, kind);
    const slice = await Log.slice(ctx.db, field, opened.past, snapshot);
    if (slice.length === 0) {
      if (held.job !== undefined || held.failure !== undefined)
        await ctx.db.replace("fieldControl", held._id, { field, term: held.term });
      return { cuts: [], more: false, term: held.term };
    }
    const cuts = await opened.fold(ctx.db, slice);
    const last = slice[slice.length - 1];
    const past = last === undefined ? opened.past : { ts: last.ts, seq: last.seq };
    const more =
      (await Log.more(ctx.db, field, past, snapshot)) || (await Log.pending(ctx.db, field, past));
    const term = held.term + 1;
    await ctx.db.replace("fieldControl", held._id, { field, term });
    return { cuts, more, term };
  },
});

/** {@link Control} */
export const hand = mutation({
  args: { field: v.string(), term: v.number(), job: v.string() },
  returns: v.null(),
  handler: async (ctx, { field, term, job }) => {
    const held = await controlled(ctx, field);
    if (held !== null) await ctx.db.patch("fieldControl", held._id, { term, job });
    return null;
  },
});

/** {@link Wedged} */
export const wedge = mutation({
  args: { field: v.string(), message: v.string() },
  returns: v.null(),
  handler: async (ctx, { field, message }) => {
    const held = await controlled(ctx, field);
    if (held !== null)
      await ctx.db.replace("fieldControl", held._id, {
        field,
        term: held.term,
        failure: { code: "EMBEDDED_INVARIANT", message },
      });
    return null;
  },
});

/** {@link Capability} */
export const caps = query({
  args: { identity: v.optional(v.string()), fields: v.array(v.string()) },
  returns: v.array(v.string()),
  handler: async (ctx, { identity, fields }) => {
    const secret = await Secret.find(ctx.db);
    if (secret === undefined) return [];
    const capabilities = new Capabilities(secret);
    return fields.map((field) => capabilities.cap(identity, field, 0));
  },
});

/** {@link Feed} */
export const feed = query({
  args: {
    identity: v.optional(v.string()),
    fields: v.array(
      v.object({
        field: v.string(),
        cursor: v.union(cursorValidator, v.null()),
        cap: v.optional(v.string()),
      }),
    ),
  },
  returns: v.array(feedValidator),
  handler: async (ctx, { identity, fields }) => {
    const capabilities = await Capabilities.open(ctx.db);
    const lineage = new Lineage(ctx.db);
    return await Promise.all(
      fields.map(async ({ field, cursor, cap }) => {
        capabilities.check(identity, field, 0, cap);
        const held = await Field.open(ctx.db, field, { kind: "value" });
        const shown = held.shown;
        const { rows, past, more, values } = await Log.feed(ctx.db, field, cursor, shown);
        return {
          rows,
          shown: shown.bytes,
          cursor: past,
          more,
          named: await lineage.pairs(values),
        };
      }),
    );
  },
});

/** {@link Carried} */
export const lineages = query({
  args: { rows: v.array(v.object({ table: v.string(), id: v.string() })) },
  returns: v.array(v.string()),
  handler: async (ctx, { rows }) => await new Lineage(ctx.db).of(rows),
});

export const named = query({
  args: { rows: v.array(v.object({ table: v.string(), lineage: v.string() })) },
  returns: v.array(v.union(v.string(), v.null())),
  handler: async (ctx, { rows }) => await new Lineage(ctx.db).hosted(rows),
});

export const experimental_reuseContext = true;
