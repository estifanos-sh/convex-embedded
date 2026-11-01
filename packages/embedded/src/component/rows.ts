import { v } from "convex/values";

import { hostedError } from "../lib/error";
import type { Usage } from "../lib/limit";
import { Writer } from "../sequence/id";
import { api } from "./_generated/api";
import { Meter } from "./meter";
import { Collection } from "./collection";
import { Grants } from "./grants";
import { type PageInput, Pages, pageValidator, registeredValidator, scopeValidator } from "./pages";
import { Joins } from "./joins";
import { Pass } from "./pass";
import { pinAnswerValidator, pinValidator } from "./sequenced/answers";
import { Audit } from "./sequenced/audit";
import { Owed } from "./sequenced/owed";
import { Pins } from "./sequenced/pins";
import { Retired } from "./sequenced/retired";
import { handlesValidator } from "./sequenced/handles";
import { Stamp } from "./stamp";
import { type Id, internalMutation, mutation, query } from "./server";
import type { Retired as RetiredLaw } from "../../../../docs/spec/fields/pins.yaml";
import type { Hold, Signed } from "../../../../docs/spec/sync/pages.yaml";

/** A re-run mutation reads and writes at most this many pages. */
const MAX_PAGES = 6;

const pageDocument = v.object({
  _id: v.id("pages"),
  _creationTime: v.number(),
  ...pageValidator.fields,
});

/**
 * The pages named, each `null` when the scope does not hold it, and the deployment's era, which a
 * caller whose scope names another answers instead (`rotate`).
 */
export const read = query({
  args: { ...scopeValidator, pageIds: v.array(v.id("pages")) },
  returns: v.object({ era: v.number(), pages: v.array(v.union(pageDocument, v.null())) }),
  handler: async (ctx, { pageIds, ...scope }) => {
    await new Stamp(ctx.db).ensure();
    if (pageIds.length > MAX_PAGES)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An embedded page read names too many pages.");
    const pages = new Pages(ctx);
    return { era: await pages.era(), pages: await pages.read(scope, pageIds) };
  },
});

/** {@link Hold}, {@link Signed}, {@link RetiredLaw}: each group's pages, and each pin's answer. */
export const hold = mutation({
  args: {
    ...scopeValidator,
    groups: v.array(
      v.object({
        digest: v.string(),
        grant: v.string(),
        replaces: v.optional(v.id("pages")),
        pages: v.array(registeredValidator),
      }),
    ),
    pins: v.array(pinValidator),
  },
  returns: v.object({
    era: v.number(),
    groups: v.array(v.union(v.array(v.id("pages")), v.literal("closed"), v.literal("refused"))),
    pinned: v.array(pinAnswerValidator),
  }),
  handler: async (ctx, { groups, pins, ...scope }) => {
    await Stamp.admit(ctx);
    const pages = new Pages(ctx);
    const era = await pages.era();
    if (era !== scope.era) return { era, groups: [], pinned: [] };
    const writer = Writer.replica(scope.replicaId).hex;
    if (await new Retired(ctx.db).has(writer))
      return { era, groups: groups.map(() => "closed" as const), pinned: [] };
    const { granted, secret } = await new Grants(ctx).redeem(scope, groups);
    const held: (Id<"pages">[] | "closed" | "refused")[] = [];
    const closing: Id<"pages">[] = [];
    const writes: { at: number; replaces?: Id<"pages">; pages: PageInput[]; grant: string }[] = [];
    for (const [index, { digest, grant, replaces, pages: registered }] of groups.entries()) {
      if (granted[index] !== true) {
        if (grant !== "") held.push("refused");
        else {
          if (replaces !== undefined) closing.push(replaces);
          held.push("closed");
        }
        continue;
      }
      const inputs = await pages.registered(scope, replaces, registered);
      if (inputs === undefined) {
        held.push("closed");
        continue;
      }
      writes.push({
        at: held.length,
        ...(replaces === undefined ? {} : { replaces }),
        pages: inputs,
        grant: digest,
      });
      held.push([]);
    }
    for (const id of closing) await pages.delete(scope, id);
    for (const { at, replaces, pages: inputs, grant } of writes)
      held[at] = await pages.write(scope, replaces, inputs, grant);
    const pinned =
      pins.length === 0 ? [] : await Pins.held(ctx, secret, writer, scope.identity, pins);
    return { era, groups: held, pinned };
  },
});

/**
 * The deployment's era and the grant of each registration group's digest read under the scope, an
 * empty one for an empty digest, or `null` before the key exists: what a read answers its
 * registration with, in one call after its runs.
 */
export const sign = query({
  args: { ...scopeValidator, digests: v.array(v.string()) },
  returns: v.object({ era: v.number(), grants: v.union(v.array(v.string()), v.null()) }),
  handler: async (ctx, { digests, ...scope }) => {
    await new Stamp(ctx.db).ensure();
    const [era, grants] = await Promise.all([
      new Pages(ctx).era(),
      new Grants(ctx).sign(scope, digests),
    ]);
    return { era, grants };
  },
});

/**
 * The deployment's era alone: a span reads nothing a replica or a writer of a page writes, so
 * no device's call runs it again.
 */
export const era = query({
  args: {},
  returns: v.number(),
  handler: async (ctx) => await new Pages(ctx).era(),
});

/**
 * Applies what a replica took up of its pages' answers, in order, while the transaction holds back
 * as much as the largest one applied spent past a step's reserve, as a read tiles a page: the
 * first always, so each call moves on. How many it applied, the replica sending the rest again,
 * beside the deployment's era: none under a scope of another.
 */
export const acknowledge = mutation({
  args: {
    ...scopeValidator,
    pages: v.array(
      v.object({
        pageId: v.id("pages"),
        base: v.number(),
        changed: v.array(v.object({ table: v.string(), rowId: v.string(), hash: v.string() })),
        removed: v.array(v.object({ table: v.string(), rowId: v.string() })),
        result: v.optional(v.string()),
      }),
    ),
  },
  returns: v.object({ era: v.number(), acknowledged: v.number() }),
  handler: async (ctx, { pages, ...scope }) => {
    await Stamp.admit(ctx);
    const held = new Pages(ctx);
    const era = await held.era();
    if (era !== scope.era) return { era, acknowledged: 0 };
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    let acknowledged = 0;
    for (const { pageId, base, changed, removed, result } of pages) {
      if (acknowledged > 0 && !(await meter.reserve(Meter.plus(Meter.STEP, most)))) break;
      const before = await meter.used();
      await held.acknowledge(scope, pageId, base, changed, removed, result);
      most = Meter.most(most, before, await meter.used());
      acknowledged += 1;
    }
    return { era, acknowledged };
  },
});

/**
 * Closes `pageIds` in order, as many as the transaction holds room for, and answers those beside
 * the deployment's era: none under a scope of another.
 */
export const close = mutation({
  args: { ...scopeValidator, pageIds: v.array(v.id("pages")) },
  returns: v.object({ era: v.number(), closed: v.array(v.id("pages")) }),
  handler: async (ctx, { pageIds, ...scope }) => {
    await Stamp.admit(ctx);
    const held = new Pages(ctx);
    const era = await held.era();
    if (era !== scope.era) return { era, closed: [] };
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    const closed: Id<"pages">[] = [];
    for (const pageId of pageIds) {
      if (closed.length > 0 && !(await meter.reserve(Meter.plus(Meter.STEP, most)))) break;
      const before = await meter.used();
      await held.delete(scope, pageId);
      most = Meter.most(most, before, await meter.used());
      closed.push(pageId);
    }
    return { era, closed };
  },
});

/** One step of the pass `key` names (`Pass`). */
export const pass = internalMutation({
  args: { key: v.string() },
  returns: v.null(),
  handler: async (ctx, { key }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Pass(ctx).run(key, async (work) => {
      switch (work.pass) {
        case "prune":
          return (await new Pages(ctx).forget(new Meter(ctx), work.pageId)) ? work : null;
        case "release":
          return (await new Collection(ctx).run(work.selection)) ? work : null;
        case "sweep":
          return (await new Joins(ctx.db).sweep(work.join, new Meter(ctx))) ? work : null;
        case "audit":
          return await new Audit(ctx).step(work);
      }
    });
    return null;
  },
});

/**
 * An operator's action after a deployment restore: every replica is answered the new era
 * and opens its pages again at the new era, and the old era's pages are collected in slices.
 */
export const rotate = mutation({
  args: {},
  returns: v.number(),
  handler: async (ctx) => {
    await Stamp.admit(ctx);
    const { from, to } = await new Pages(ctx).rotate();
    await new Pass(ctx).start({ pass: "release", selection: { era: from } });
    return to;
  },
});

/**
 * Removes a replica a cleared store left: its pages, and its pins and snapshot holds
 * (`sequencer.unpin`), in slices. It never pushes again, so nothing else would release a pin or a
 * hold that keeps a field's floor; its mark refuses what a hold or push of it commits after
 * ({@link RetiredLaw}).
 */
export const remove = mutation({
  args: {
    identity: v.optional(v.string()),
    replicaId: v.string(),
    handles: v.optional(handlesValidator),
  },
  returns: v.null(),
  handler: async (ctx, { handles, ...selection }) => {
    await Stamp.admit(ctx);
    await new Owed(ctx, handles).check();
    await Retired.write(ctx.db, Writer.replica(selection.replicaId).hex);
    await new Pass(ctx).start({ pass: "release", selection });
    await ctx.scheduler.runAfter(0, api.sequencer.unpin, {
      replicaId: selection.replicaId,
      ...(handles === undefined ? {} : { handles }),
    });
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
