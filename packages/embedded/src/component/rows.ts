import { v } from "convex/values";

import { hostedError } from "../lib/error";
import { api, internal } from "./_generated/api";
import { Allowance } from "./allowance";
import { Collection, collectionValidator } from "./collection";
import { Fan, fanCursorValidator } from "./fan";
import { changedRowValidator } from "./model";
import { Flags } from "./flags";
import { Grants } from "./grants";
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

/**
 * Files a page's `pending` holders as the clusters they bridge merge, in bounded steps, then
 * dirties the page: a write fanned while one was pending could not reach it.
 */
export const place = internalMutation({
  args: { pageId: v.id("pages"), settled: v.boolean() },
  returns: v.null(),
  handler: async (ctx, { pageId, settled }) => {
    const allowance = new Allowance(ctx);
    const holders = new Holders(ctx, allowance);
    const flags = new Flags(ctx);
    const flag = await flags.read(pageId);
    const room = await allowance.room(PENDING_HOLDERS);
    const waiting = await ctx.db
      .query("holders")
      .withIndex("by_pageid_and_pending", (q) => q.eq("pageId", pageId).eq("pending", true))
      .take(room);
    let filed = false;
    let done = 0;
    for (const holder of waiting) {
      if (await allowance.spent()) break;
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
    const allowance = new Allowance(ctx);
    const holders = new Holders(ctx, allowance);
    const flag = await new Flags(ctx).read(pageId);
    const room = await allowance.room(PRUNED_HOLDERS);
    const stale = await ctx.db
      .query("holders")
      .withIndex("by_pageid_and_generation", (q) =>
        flag === null
          ? q.eq("pageId", pageId)
          : q.eq("pageId", pageId).lt("generation", flag.generation),
      )
      .take(room);
    for (const holder of stale) {
      if (await allowance.spent()) break;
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

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
