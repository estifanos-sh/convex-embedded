import { makeFunctionReference, signJwt } from "convex/server";
import { ConvexError, type GenericId, v } from "convex/values";

import { AUDIENCE } from "../../../../../demos/notes/lib/signin";
import { replicated } from "./_embedded/attachments";
import type { Unreturned } from "../../../../../docs/spec/sync/pages.yaml";

/** Row `n` of `run`, naming `file` when it is given. */
export const attach = replicated.mutation({
  args: { run: v.string(), n: v.number(), file: v.optional(v.id("_storage")) },
  handler: async (ctx, { run, n, file }) => {
    await ctx.db.insert("attachments", { run, n, ...(file === undefined ? {} : { file }) });
    return null;
  },
});

/**
 * Row `n` of `run`, unless the run is flagged: the flag is the deployment's alone, so a device's
 * run makes the row and the deployment's does not.
 */
export const jot = replicated.mutation({
  args: { run: v.string(), n: v.number() },
  handler: async (ctx, { run, n }) => {
    const flagged = await ctx.db
      .query("flags")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first();
    return flagged === null ? await ctx.db.insert("attachments", { run, n }) : null;
  },
});

/** Every row of `run` renumbered `by` past its `n`, found by the run rather than named. */
export const renumber = replicated.mutation({
  args: { run: v.string(), by: v.number() },
  handler: async (ctx, { run, by }) => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    for (const row of rows) await ctx.db.patch(row._id, { n: row.n + by });
    return null;
  },
});

/**
 * The rows of `run`, by `n`, each whole with what `_storage` holds of its file, so a device holds
 * the rows and the files they name ({@link Unreturned}).
 */
export const list = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return await Promise.all(
      rows.map(async (row) => {
        const stored =
          row.file === undefined ? null : await ctx.db.system.get("_storage", row.file);
        return {
          ...row,
          file: row.file ?? null,
          sha256: stored?.sha256 ?? null,
          size: stored?.size ?? null,
        };
      }),
    );
  },
});

/** The rows of `run` whole, by `n`, reading nothing of the files they name. */
export const bare = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect(),
});

/** Each row of `run` whole, with a URL for its file's bytes, by `n` ({@link Unreturned}). */
export const urls = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    return await Promise.all(
      rows.flatMap((row) =>
        row.file === undefined
          ? []
          : [ctx.storage.getUrl(row.file).then((url) => ({ ...row, url }))],
      ),
    );
  },
});

/** What `getUrl` is asked of the file each row of `run` names and no caller is told: `named` answers
 * the files' ids, and otherwise nothing at all ({@link Unreturned}). */
export const peeked = replicated.query({
  args: { run: v.string(), named: v.boolean() },
  handler: async (ctx, { run, named }) => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const files = rows.flatMap((row) => (row.file === undefined ? [] : [row.file]));
    for (const file of files) await ctx.storage.getUrl(file);
    return named ? files : null;
  },
});

/** The stored file's URL, read as a query watches it. */
export const link = replicated.query({
  args: { id: v.id("_storage") },
  handler: (ctx, { id }) => ctx.storage.getUrl(id),
});

const stored = makeFunctionReference<
  "mutation",
  { run: string; n: number; bytes: ArrayBuffer; type: string },
  GenericId<"_storage">
>("attachments:store");

/** Row `n` of `run`, naming the file `bytes` stored by this mutation (`bench/stored.ts`). */
export const store = replicated.mutation({
  args: { run: v.string(), n: v.number(), bytes: v.bytes(), type: v.string() },
  handler: async (ctx, { run, n, bytes, type }) => {
    const file = await ctx.storage.store(new Blob([bytes], { type }));
    await ctx.db.insert("attachments", { run, n, file });
    return file;
  },
});

/** Rows `n` and `n + 1` of `run`: one file stored here, the next by a nested call of `store`. */
export const storeNested = replicated.mutation({
  args: { run: v.string(), n: v.number(), first: v.bytes(), second: v.bytes() },
  handler: async (ctx, { run, n, first, second }) => {
    const file = await ctx.storage.store(new Blob([first]));
    await ctx.db.insert("attachments", { run, n, file });
    await ctx.runMutation(stored, { run, n: n + 1, bytes: second, type: "" });
    return null;
  },
});

const ping = makeFunctionReference<"mutation", { run: string }>("deferredJobs:ping");

/**
 * Stores `bytes` and schedules `ping` an hour out, then walks `_storage` and
 * `_scheduled_functions` newest first: whether each walk's first document is the one this run
 * wrote, as a Convex transaction reads its own writes.
 */
export const storeWalked = replicated.mutation({
  args: { run: v.string(), bytes: v.bytes() },
  handler: async (ctx, { run, bytes }) => {
    const file = await ctx.storage.store(new Blob([bytes]));
    const job = await ctx.scheduler.runAfter(3_600_000, ping, { run });
    const newestFile = await ctx.db.system.query("_storage").order("desc").first();
    const newestJob = await ctx.db.system.query("_scheduled_functions").order("desc").first();
    return { stored: newestFile?._id === file, scheduled: newestJob?._id === job };
  },
});

/**
 * The `_scheduled_functions` and `_storage` walks, then each of `jobs` and `files`, the old one and
 * the new, as this query reads them.
 */
export const seen = replicated.query({
  args: { jobs: v.array(v.id("_scheduled_functions")), files: v.array(v.id("_storage")) },
  handler: async (ctx, { jobs, files }) => {
    const age = (ids: readonly string[], id: string) => ["old", "new"][ids.indexOf(id)];
    const read: string[] = [];
    for (const { _id, state } of await ctx.db.system.query("_scheduled_functions").collect())
      read.push(`walked ${age(jobs, _id)} job ${state.kind}`);
    for (const { _id } of await ctx.db.system.query("_storage").collect())
      read.push(`walked ${age(files, _id)} file`);
    for (const id of jobs) read.push(`job ${(await ctx.db.system.get(id))?.state.kind ?? "none"}`);
    for (const id of files) {
      const got = (await ctx.db.system.get(id))?.size ?? "none";
      const metadata = (await ctx.storage.getMetadata(id))?.size ?? "none";
      const url = (await ctx.storage.getUrl(id)) === null ? "none" : "url";
      read.push(`file ${got} ${metadata} ${url}`);
    }
    return read;
  },
});

const seenRef = makeFunctionReference<
  "query",
  { jobs: GenericId<"_scheduled_functions">[]; files: GenericId<"_storage">[] },
  string[]
>("attachments:seen");

/**
 * Schedules a job and stores a file. Handed an earlier run's `job` and `file`, it also cancels the
 * one and deletes the other, and answers what a stale and a fresh query read after.
 */
export const restaged = replicated.mutation({
  args: { job: v.optional(v.id("_scheduled_functions")), file: v.optional(v.id("_storage")) },
  handler: async (ctx, old) => {
    const job = await ctx.scheduler.runAfter(3_600_000, ping, { run: "stale" });
    const file = await ctx.storage.store(new Blob(["staged"]));
    if (old.job === undefined || old.file === undefined) return { job, file };
    await ctx.scheduler.cancel(old.job);
    await ctx.storage.delete(old.file);
    const asked = { jobs: [old.job, job], files: [old.file, file] };
    return {
      stale: await ctx.runQuery(seenRef, asked, { useStaleSnapshot: true }),
      fresh: await ctx.runQuery(seenRef, asked),
    };
  },
});

/** Stores `bytes` and throws: the mutation stores nothing. */
export const storeThenThrow = replicated.mutation({
  args: { run: v.string(), n: v.number(), bytes: v.bytes() },
  handler: async (ctx, { run, n, bytes }) => {
    const file = await ctx.storage.store(new Blob([bytes]));
    await ctx.db.insert("attachments", { run, n, file });
    throw new ConvexError("thrown after storing");
  },
});

/** The bytes and type of `file` as this mutation reads it, and the file reads its run counted. */
export const read = replicated.mutation({
  args: { file: v.id("_storage") },
  handler: async (ctx, { file }) => {
    const blob = await ctx.storage.get(file);
    const { filesRead, fileReadBytes } = await ctx.meta.getTransactionMetrics();
    return {
      bytes: blob === null ? null : await blob.arrayBuffer(),
      type: blob?.type ?? null,
      filesRead: filesRead.used,
      fileReadBytes: fileReadBytes.used,
    };
  },
});

/** A token this deployment signs for `subject`. */
export const sign = replicated.mutation({
  args: { subject: v.string() },
  handler: async (_ctx, { subject }) =>
    await signJwt({ claims: { sub: subject, aud: AUDIENCE }, expiresInSeconds: 60 }),
});

export const experimental_reuseContext = true;
