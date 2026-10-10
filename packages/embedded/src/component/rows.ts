import { v } from "convex/values";

import { hostedError } from "../lib/error";
import { api, internal } from "./_generated/api";
import { Allowance } from "./allowance";
import { Collection, collectionValidator } from "./collection";
import { FAN_ROWS, Fan, changedRowValidator, fanCursorValidator } from "./fan";
import { Flags } from "./flags";
import { Holders } from "./holders";
import { Pages, pageInputValidator, pageValidator, scopeValidator } from "./pages";
import { internalMutation, mutation, query } from "./server";

/** Pending holders one `rows.place` step reads; each scans the roots it bridges. */
const PENDING_HOLDERS = 256;
/** Stale holders one `rows.prune` step reads, as its allowance admits. */
const PRUNED_HOLDERS = 256;

/** A re-run mutation reads and writes at most this many pages. */
const MAX_PAGES = 6;

const pageDocument = v.object({
  _id: v.id("pages"),
  _creationTime: v.number(),
  ...pageValidator.fields,
});

export const read = query({
  args: { ...scopeValidator, pageIds: v.array(v.id("pages")) },
  returns: v.array(v.union(pageDocument, v.null())),
  handler: async (ctx, { pageIds, ...scope }) => {
    if (pageIds.length > MAX_PAGES)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An embedded page read names too many pages.");
    return await new Pages(ctx).read(scope, pageIds);
  },
});

export const inbox = query({
  args: scopeValidator,
  returns: v.array(v.id("pages")),
  handler: async (ctx, scope) => await new Pages(ctx).inbox(scope),
});

export const write = mutation({
  args: {
    ...scopeValidator,
    replaces: v.optional(v.id("pages")),
    pages: v.array(pageInputValidator),
  },
  returns: v.array(v.id("pages")),
  handler: async (ctx, { replaces, pages, ...scope }) =>
    await new Pages(ctx).write(scope, replaces, pages),
});

export const close = mutation({
  args: { ...scopeValidator, pageId: v.id("pages") },
  returns: v.boolean(),
  handler: async (ctx, { pageId, ...scope }) => await new Pages(ctx).delete(scope, pageId),
});

/**
 * The rows a replicated mutation wrote, handed to the fan: one job per `FAN_ROWS`, scheduled
 * without reading or writing a document, so the write takes on no contention here.
 */
export const changed = mutation({
  args: { rows: v.array(changedRowValidator) },
  returns: v.null(),
  handler: async (ctx, { rows }) => {
    for (let start = 0; start < rows.length; start += FAN_ROWS) {
      await ctx.scheduler.runAfter(0, internal.rows.fan, {
        rows: rows.slice(start, start + FAN_ROWS),
      });
    }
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

/**
 * Files a page's `pending` holders as the clusters they bridge merge, in bounded steps, then
 * dirties the page: a write fanned while one was pending could not reach it.
 */
export const place = internalMutation({
  args: { pageId: v.id("pages"), settled: v.boolean() },
  returns: v.null(),
  handler: async (ctx, { pageId, settled }) => {
    const allowance = new Allowance();
    const holders = new Holders(ctx, allowance);
    const flags = new Flags(ctx, allowance);
    const flag = await flags.read(pageId);
    const room = allowance.room(PENDING_HOLDERS);
    const waiting = await ctx.db
      .query("holders")
      .withIndex("by_pageid_and_pending", (q) => q.eq("pageId", pageId).eq("pending", true))
      .take(room);
    allowance.read(waiting);
    let filed = false;
    let done = 0;
    for (const holder of waiting) {
      if (allowance.spent) break;
      if (flag === null || holder.generation < flag.generation) await holders.remove(holder);
      else if (await holders.settle(holder)) filed = true;
      else break;
      done += 1;
    }
    if (done < waiting.length || waiting.length === room) {
      await ctx.scheduler.runAfter(0, internal.rows.place, { pageId, settled: settled || filed });
      return null;
    }
    if (flag !== null && (settled || filed)) await flags.mark(pageId, flag.generation);
    return null;
  },
});

/** Deletes the clusters their last holder left, one slice at a time. */
export const sweep = internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    if (await new Holders(ctx).sweep()) {
      await ctx.scheduler.runAfter(0, internal.rows.sweep, {});
    }
    return null;
  },
});

/**
 * Deletes a page's holders of generations before its flag's, or all of them once the page is
 * gone, one slice at a time.
 */
export const prune = internalMutation({
  args: { pageId: v.id("pages") },
  returns: v.null(),
  handler: async (ctx, { pageId }) => {
    const allowance = new Allowance();
    const holders = new Holders(ctx, allowance);
    const flag = await new Flags(ctx, allowance).read(pageId);
    const room = allowance.room(PRUNED_HOLDERS);
    const stale = await ctx.db
      .query("holders")
      .withIndex("by_pageid_and_generation", (q) =>
        flag === null
          ? q.eq("pageId", pageId)
          : q.eq("pageId", pageId).lt("generation", flag.generation),
      )
      .take(room);
    allowance.read(stale);
    for (const holder of stale) {
      if (allowance.spent) break;
      await holders.remove(holder);
    }
    if (room === 0 || stale.length > 0) {
      await ctx.scheduler.runAfter(0, internal.rows.prune, { pageId });
    }
    return null;
  },
});

export const epoch = query({
  args: {},
  returns: v.number(),
  handler: async (ctx) => await new Pages(ctx).epoch(),
});

/**
 * An operator's action after a deployment restore: every replica is answered `EMBEDDED_REBASE`
 * and opens its pages again at the new epoch, and the old epoch's pages are collected in slices.
 */
export const rotate = mutation({
  args: {},
  returns: v.number(),
  handler: async (ctx) => {
    const { from, to } = await new Pages(ctx).rotate();
    await ctx.scheduler.runAfter(0, internal.rows.collect, { selection: { epoch: from } });
    return to;
  },
});

/** Removes a replica a cleared store left: its pages and holders, in slices. */
export const remove = mutation({
  args: { identity: v.optional(v.string()), replicaId: v.string() },
  returns: v.null(),
  handler: async (ctx, selection) => {
    await ctx.scheduler.runAfter(0, internal.rows.collect, { selection });
    return null;
  },
});

export const collect = internalMutation({
  args: { selection: collectionValidator },
  returns: v.null(),
  handler: async (ctx, { selection }) => {
    if (await new Collection(ctx).run(selection)) {
      await ctx.scheduler.runAfter(0, internal.rows.collect, { selection });
    }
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
    if (await new Fan(ctx).touch(table)) {
      await ctx.scheduler.runAfter(0, api.rows.touch, { table });
    }
    return null;
  },
});
