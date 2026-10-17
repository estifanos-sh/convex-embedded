import { v } from "convex/values";

import { hostedError } from "../lib/error";
import { api, internal } from "./_generated/api";
import { Meter } from "./meter";
import { Collection } from "./collection";
import { Fan, fanCursorValidator } from "./fan";
import { changedRowValidator } from "./model";
import { Flags } from "./flags";
import { Grants } from "./grants";
import { Holders } from "./holders";
import { Pages, pageInputValidator, pageValidator, scopeValidator } from "./pages";
import { Pass, type Work } from "./pass";
import { internalMutation, mutation, query, type Id, type MutationCtx } from "./server";

/** Pending holders one place step reads; each scans the roots it bridges. */
const PENDING_HOLDERS = 256;
/** Stale holders one prune step reads, as its meter admits. */
const PRUNED_HOLDERS = 256;

/** A re-run mutation reads and writes at most this many pages. */
const MAX_PAGES = 6;

const pageDocument = v.object({
  _id: v.id("pages"),
  _creationTime: v.number(),
  ...pageValidator.fields,
});

/**
 * The pages named, each `null` when the scope does not hold it, and the deployment's epoch, which a
 * caller whose scope names another answers instead (`rotate`).
 */
export const read = query({
  args: { ...scopeValidator, pageIds: v.array(v.id("pages")) },
  returns: v.object({ epoch: v.number(), pages: v.array(v.union(pageDocument, v.null())) }),
  handler: async (ctx, { pageIds, ...scope }) => {
    if (pageIds.length > MAX_PAGES)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An embedded page read names too many pages.");
    const pages = new Pages(ctx);
    return { epoch: await pages.epoch(), pages: await pages.read(scope, pageIds) };
  },
});

/** The replica's dirty pages (`Pages.inbox`), and the deployment's epoch, as `read` answers it. */
export const inbox = query({
  args: scopeValidator,
  returns: v.object({ epoch: v.number(), pageIds: v.array(v.id("pages")) }),
  handler: async (ctx, scope) => {
    const pages = new Pages(ctx);
    return { epoch: await pages.epoch(), pageIds: await pages.inbox(scope) };
  },
});

export const write = mutation({
  args: {
    ...scopeValidator,
    replaces: v.optional(v.id("pages")),
    pages: v.array(pageInputValidator),
    /** The granted registration group these pages are, when a hold writes them. */
    grant: v.optional(v.string()),
  },
  returns: v.array(v.id("pages")),
  handler: async (ctx, { replaces, pages, grant, ...scope }) =>
    await new Pages(ctx).write(scope, replaces, pages, grant),
});

/** The grant of a registration `digest` read under the scope, or `null` before the key exists. */
export const sign = query({
  args: { ...scopeValidator, digest: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, { digest, ...scope }) => await new Grants(ctx).sign(scope, digest),
});

/**
 * Whether `grant` is the deployment's grant of `digest` under the scope; a hold that finds no key
 * makes it, so the registrations read after it are granted.
 */
export const redeem = mutation({
  args: { ...scopeValidator, digest: v.string(), grant: v.string() },
  returns: v.boolean(),
  handler: async (ctx, { digest, grant, ...scope }) => {
    const grants = new Grants(ctx);
    if (await grants.verify(scope, digest, grant)) return true;
    await grants.open();
    return false;
  },
});

export const close = mutation({
  args: { ...scopeValidator, pageId: v.id("pages") },
  returns: v.boolean(),
  handler: async (ctx, { pageId, ...scope }) => await new Pages(ctx).delete(scope, pageId),
});

/**
 * The rows a hosted mutation wrote, handed to the fan (`Fan.schedule`); a replay hands its rows
 * over in its commit.
 */
export const changed = mutation({
  args: { rows: v.array(changedRowValidator) },
  returns: v.null(),
  handler: async (ctx, { rows }) => {
    await new Fan(ctx).schedule(rows);
    return null;
  },
});

/** Dirties the pages the rows reach, and schedules the rest once its budget is spent. */
export const fan = internalMutation({
  args: { rows: v.array(changedRowValidator), at: v.optional(fanCursorValidator) },
  returns: v.null(),
  handler: async (ctx, { rows, at }) => {
    const rest = await new Fan(ctx).run(rows, at);
    if (rest !== null) {
      await ctx.scheduler.runAfter(0, internal.rows.fan, {
        rows: rows.slice(rest.row),
        at: { ...rest, row: 0 },
      });
    }
    return null;
  },
});

/** One step of the pass `key` names (`Pass`). */
export const pass = internalMutation({
  args: { key: v.string() },
  returns: v.null(),
  handler: async (ctx, { key }) => {
    await new Pass(ctx).run(key, async (work) => {
      switch (work.pass) {
        case "clusters":
          return (await new Holders(ctx).sweep()) ? work : null;
        case "place":
          return await place(ctx, work);
        case "prune":
          return (await prune(ctx, work.pageId)) ? work : null;
        case "release":
          return (await new Collection(ctx).run(work.selection)) ? work : null;
        case "touch":
          return (await new Fan(ctx).touch(work.table)) ? work : null;
      }
    });
    return null;
  },
});

/**
 * Files a page's `pending` holders as the clusters they bridge merge, in bounded steps, then
 * dirties the page: a write fanned while one was pending could not reach it.
 */
async function place(
  ctx: MutationCtx,
  work: Extract<Work, { pass: "place" }>,
): Promise<Work | null> {
  const { pageId, settled } = work;
  const meter = new Meter(ctx);
  const holders = new Holders(ctx, meter);
  const flags = new Flags(ctx);
  const flag = await flags.read(pageId);
  const room = await meter.room(PENDING_HOLDERS);
  const waiting = await ctx.db
    .query("holders")
    .withIndex("by_pageid_and_pending", (q) => q.eq("pageId", pageId).eq("pending", true))
    .take(room);
  let filed = false;
  let done = 0;
  for (const holder of waiting) {
    if (await meter.spent()) break;
    if (flag === null || holder.generation < flag.generation) await holders.remove(holder);
    else if (await holders.settle(holder)) filed = true;
    else break;
    done += 1;
  }
  if (done < waiting.length || waiting.length === room)
    return { ...work, settled: settled || filed };
  if (flag !== null && (settled || filed)) await flags.mark(pageId, flag.generation);
  return null;
}

/**
 * Deletes a page's holders of generations before its flag's, or all of them once the page is
 * gone, one slice at a time; whether any are left.
 */
async function prune(ctx: MutationCtx, pageId: Id<"pages">): Promise<boolean> {
  const meter = new Meter(ctx);
  const holders = new Holders(ctx, meter);
  const flag = await new Flags(ctx).read(pageId);
  const room = await meter.room(PRUNED_HOLDERS);
  const stale = await ctx.db
    .query("holders")
    .withIndex("by_pageid_and_generation", (q) =>
      flag === null
        ? q.eq("pageId", pageId)
        : q.eq("pageId", pageId).lt("generation", flag.generation),
    )
    .take(room);
  for (const holder of stale) {
    if (await meter.spent()) break;
    await holders.remove(holder);
  }
  return room === 0 || stale.length > 0;
}

export const epoch = query({
  args: {},
  returns: v.number(),
  handler: async (ctx) => await new Pages(ctx).epoch(),
});

/**
 * An operator's action after a deployment restore: every replica is answered the new epoch
 * and opens its pages again at the new epoch, and the old epoch's pages are collected in slices.
 */
export const rotate = mutation({
  args: {},
  returns: v.number(),
  handler: async (ctx) => {
    const { from, to } = await new Pages(ctx).rotate();
    await new Pass(ctx).start({ pass: "release", selection: { epoch: from } });
    return to;
  },
});

/**
 * Removes a replica a cleared store left: its pages and holders, and its pins (`sequencer.unpin`),
 * in slices. It never pushes again, so nothing else would release a pin that holds a field's
 * floor.
 */
export const remove = mutation({
  args: { identity: v.optional(v.string()), replicaId: v.string() },
  returns: v.null(),
  handler: async (ctx, selection) => {
    await new Pass(ctx).start({ pass: "release", selection });
    await ctx.scheduler.runAfter(0, api.sequencer.unpin, { replicaId: selection.replicaId });
    return null;
  },
});

/**
 * An operator's action after writes that bypassed the replicated builders (a dashboard edit, an
 * import, a raw mutation): dirties every page that read `table`, one slice at a time.
 */
export const touch = mutation({
  args: { table: v.string() },
  returns: v.null(),
  handler: async (ctx, { table }) => {
    await new Pass(ctx).start({ pass: "touch", table });
    return null;
  },
});

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
