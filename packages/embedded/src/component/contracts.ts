import { type Infer, v } from "convex/values";

import { handlesValidator } from "./handles";
import { Reset } from "./reset";
import { Ancestry } from "./sequenced/ancestry";
import { Replicas } from "./sequenced/replicas";
import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { Contract } from "./contract";
import { Writer } from "../sequence/writer";
import { internalMutation, mutation, query, type QueryCtx } from "./server";
import type { Diverged, Rotated } from "../../../../docs/spec/sync/drift.yaml";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type {
  Denied,
  Ended,
  Epoch,
  Folded,
  Ids,
  Minted,
} from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const standingValidator = v.union(
  v.literal("current"),
  v.literal("reset"),
  v.literal("stalled"),
  v.literal("stale"),
  v.literal("unsealed"),
);

/** docs/spec/sync/reset.md, Stamp; {@link Sealed} */
async function standing(db: QueryCtx["db"]): Promise<Infer<typeof standingValidator>> {
  const stamped = await new Stamp(db).read();
  if (stamped === "current") return (await Secret.find(db)) === undefined ? "unsealed" : stamped;
  return stamped === "reset" && (await Stamp.stalled(db)) ? "stalled" : stamped;
}

/** docs/spec/sync/reset.md, Stamp; {@link Sealed} */
export const read = query({
  get args() {
    return {};
  },
  get returns() {
    return standingValidator;
  },
  handler: async (ctx) => await standing(ctx.db),
});

/** {@link Sealed} {@link Epoch} {@link Denied} {@link Diverged} */
export const identity = query({
  get args() {
    return {
      answered: v.optional(
        v.object({ writers: v.array(v.bytes()), through: v.optional(v.number()) }),
      ),
    };
  },
  get returns() {
    return v.object({
      standing: standingValidator,
      epoch: v.union(v.object({ id: v.string(), first: v.boolean() }), v.null()),
      denied: v.array(
        v.object({ writer: v.string(), field: v.string(), counter: v.number(), code: v.string() }),
      ),
      diverged: v.boolean(),
    });
  },
  handler: async (ctx, { answered }) => {
    const stood = await standing(ctx.db);
    const epoch = stood === "current" ? await new Stamp(ctx.db).epoch() : null;
    const hexes = (answered?.writers ?? []).map((writer) => new Writer(new Uint8Array(writer)).hex);
    const denied = [];
    if (epoch !== null)
      for (const writer of new Set(hexes))
        for (const denial of await Reset.denied(ctx.db, writer)) denied.push({ writer, ...denial });
    const [newest] = hexes;
    const through = answered?.through;
    const diverged =
      stood === "current" &&
      newest !== undefined &&
      through !== undefined &&
      (!(await Ancestry.filed(ctx.db, newest)) || (await Replicas.below(ctx.db, newest, through)));
    return { standing: stood, epoch, denied, diverged };
  },
});

/** {@link Minted}, {@link Folded}; docs/spec/sync/reset.md, Begin */
export const reset = mutation({
  get args() {
    return { handles: v.optional(handlesValidator()) };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { handles }) => {
    await Stamp.begin(ctx, handles);
    return null;
  },
});

/** {@link Ids} */
export const reminting = query({
  get args() {
    return { slice: v.number() };
  },
  get returns() {
    return v.union(
      v.null(),
      v.object({
        index: v.number(),
        table: v.string(),
        after: v.number(),
        id: v.optional(v.string()),
      }),
    );
  },
  handler: async (ctx, { slice }) => {
    const resume = await Stamp.reminting(ctx.db, slice);
    if (resume === undefined) return null;
    return {
      index: resume.index ?? 0,
      table: resume.table,
      after: resume.after,
      ...(resume.id === undefined ? {} : { id: resume.id }),
    };
  },
});

/** {@link Minted}, {@link Epoch}, {@link Ended} */
export const reminted = mutation({
  get args() {
    return {
      slice: v.number(),
      table: v.optional(v.string()),
      after: v.number(),
      id: v.optional(v.string()),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { slice, table, after, id }) => {
    const { row } = await Contract.open(ctx.db);
    const resume = await Stamp.reminting(ctx.db, slice);
    if (row === null || resume === undefined) return null;
    if (table === undefined) await Stamp.ended(ctx, row._id);
    else
      await Stamp.start(ctx, {
        kind: "remint",
        table,
        after,
        ...(resume.index === undefined ? {} : { index: resume.index }),
        ...(id === undefined ? {} : { id }),
      });
    return null;
  },
});

/** {@link Rotated} */
export const rotate = internalMutation({
  get args() {
    return {};
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx) => {
    await Stamp.next(ctx);
    await Secret.rotate(ctx.db);
    return null;
  },
});
