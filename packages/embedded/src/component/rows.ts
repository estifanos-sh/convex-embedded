import { v } from "convex/values";

import { hostedError } from "../lib/error";
import type { Usage } from "../lib/limit";
import { Writer } from "../sequence/id";
import { api } from "./_generated/api";
import { Meter } from "./meter";
import { Collection } from "./collection";
import { Grants } from "./grants";
import { Pages, pageInputValidator, pageValidator, scopeValidator } from "./pages";
import { Joins } from "./joins";
import { Pass } from "./pass";
import { Owed } from "./sequenced/owed";
import { Retired } from "./sequenced/retired";
import { handlesValidator } from "./sequenced/handles";
import { Stamp } from "./stamp";
import { type Id, internalMutation, mutation, query } from "./server";
import type { Retired as RetiredLaw } from "../../../../docs/spec/fields/pins.yaml";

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

/** The pages of each registration group a hold writes, in order: each group's page ids. */
export const write = mutation({
  args: {
    ...scopeValidator,
    groups: v.array(
      v.object({
        replaces: v.optional(v.id("pages")),
        pages: v.array(pageInputValidator),
        /** The granted registration group these pages are. */
        grant: v.optional(v.string()),
      }),
    ),
  },
  returns: v.array(v.array(v.id("pages"))),
  handler: async (ctx, { groups, ...scope }) => {
    await Stamp.admit(ctx);
    if (await new Retired(ctx.db).has(Writer.replica(scope.replicaId).hex))
      return groups.map(() => []);
    const pages = new Pages(ctx);
    const written: Id<"pages">[][] = [];
    for (const { replaces, pages: inputs, grant } of groups)
      written.push(await pages.write(scope, replaces, inputs, grant));
    return written;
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
 * Whether each `grant` is the deployment's grant of its `digest` under the scope; a hold that
 * finds no key makes it, so the registrations read after it are granted. A scope of another era
 * than the deployment's is answered the era, and one of a retired replica that it is
 * ({@link RetiredLaw}): nothing is granted or written.
 */
export const redeem = mutation({
  args: {
    ...scopeValidator,
    digests: v.array(v.object({ digest: v.string(), grant: v.string() })),
  },
  returns: v.object({ era: v.number(), granted: v.array(v.boolean()), retired: v.boolean() }),
  handler: async (ctx, { digests, ...scope }) => {
    await Stamp.admit(ctx);
    const era = await new Pages(ctx).era();
    if (era !== scope.era) return { era, granted: [], retired: false };
    if (await new Retired(ctx.db).has(Writer.replica(scope.replicaId).hex))
      return { era, granted: [], retired: true };
    const grants = new Grants(ctx);
    const granted = await grants.verify(scope, digests);
    await grants.open();
    return { era, granted, retired: false };
  },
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
