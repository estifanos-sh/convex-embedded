import {
  makeFunctionReference,
  paginationOptsValidator,
  signJwt,
  type StorageWriter,
} from "convex/server";
import { ConvexError, v, type GenericId } from "convex/values";

import { local } from "../convex/_embedded/local";
import type { Bundled, Jwt } from "../../../../../docs/spec/errors/unsupported.yaml";
import type { Deployment } from "../../../../../docs/spec/mutations/replay.yaml";

/**
 * A file of `bytes` bytes stored on the device, built of one page's Blob: React Native's `Blob`
 * takes strings and Blobs but no `ArrayBuffer` or typed array, and this runs there too. Its blob
 * module turns each string part into a native string before it joins them, which for a file of
 * text parts holds the file several times over; a Blob part it appends from the bytes it holds.
 */
const fileArgs = { bytes: v.number() };

const file = async (
  ctx: { storage: StorageWriter },
  { bytes }: { bytes: number },
): Promise<GenericId<"_storage">> => {
  const page = new Blob(["convex-embedded".padEnd(4096, ".")]);
  const parts = Array.from({ length: Math.floor(bytes / page.size) }, () => page);
  parts.push(page.slice(0, bytes % page.size));
  return await ctx.storage.store(new Blob(parts));
};

export const fileStore = local.action({ args: fileArgs, handler: file });

export const fileKept = local.mutation({ args: fileArgs, handler: file });

/** An upload URL whose posted file is the device's alone (docs/spec/files/storage.yaml, Local). */
export const fileUploadUrl = local.mutation({
  args: {},
  handler: (ctx): Promise<string> => ctx.storage.generateUploadUrl(),
});

/**
 * Reads the stored file whole `reads` times at once, answering their lengths: `get` builds the
 * Blob of every chunk, and its size is read off it, since React Native's `Blob` has no
 * `arrayBuffer`.
 */
export const fileGet = local.action({
  args: { id: v.id("_storage"), reads: v.number() },
  handler: async (ctx, { id, reads }): Promise<(number | null)[]> =>
    await Promise.all(
      Array.from({ length: reads }, async () => (await ctx.storage.get(id))?.size ?? null),
    ),
});

/** The stored file's local URL. */
export const fileUrl = local.action({
  args: { id: v.id("_storage") },
  handler: (ctx, { id }): Promise<string | null> => ctx.storage.getUrl(id),
});

/** The stored file's digest, or `null` for none: a query holds no `ctx.storage`, so a watch of the
 * file reads its `_storage` document. */
export const fileSeen = local.query({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }): Promise<string | null> =>
    (await ctx.db.system.get(id))?.sha256 ?? null,
});

const dropArgs = { id: v.id("_storage"), refuse: v.boolean() };

/**
 * Deletes the stored file, answering its URL after and what a second delete is refused with, or
 * throwing where `refuse` (docs/spec/files/storage.yaml, Delete).
 */
const drop = async (
  ctx: { storage: StorageWriter },
  { id, refuse }: { id: GenericId<"_storage">; refuse: boolean },
): Promise<(string | null)[]> => {
  await ctx.storage.delete(id);
  if (refuse) throw new ConvexError("refused after its delete");
  const again = await ctx.storage.delete(id).then(
    () => null,
    (error: unknown) => String(error),
  );
  return [await ctx.storage.getUrl(id), again];
};

export const fileDrop = local.action({ args: dropArgs, handler: drop });

export const fileDiscard = local.mutation({ args: dropArgs, handler: drop });

/**
 * What `getUrl` answers of the stored file `id` before and after the action awaits a `fetch` its host
 * answers when it likes, a refusal caught as `null` (docs/spec/fields/sealed.yaml, Served).
 */
export const fileReread = local.action({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }): Promise<(string | null)[]> => {
    const read = () => ctx.storage.getUrl(id).catch(() => null);
    const before = await read();
    await fetch("https://host.test/");
    return [before, await read()];
  },
});

const rows = makeFunctionReference<"query", { count: number }>("local/linear:rows");

/** How many of `reads` reads of the stored file `id`'s URL are refused, the action awaiting a query
 * of its own after each (docs/spec/fields/sealed.yaml, Served). */
export const filePolled = local.action({
  args: { id: v.id("_storage"), reads: v.number() },
  handler: async (ctx, { id, reads }): Promise<number> => {
    let refused = 0;
    for (let read = 0; read < reads; read += 1) {
      await ctx.storage.getUrl(id).catch(() => (refused += 1));
      await ctx.runQuery(rows, { count: 0 });
    }
    return refused;
  },
});

const attach = makeFunctionReference<
  "mutation",
  { run: string; n: number; file: GenericId<"_storage"> },
  null
>("attachments:attach");

/**
 * A handle of `attachments:attach`, or an audit log entry, which a local function cannot reach
 * ({@link Deployment}): each asked as a linked package's `createFunctionHandle` or `log.audit` asks
 * it, through convex-js's syscall, which no bundle sees in an application's own text ({@link Bundled}).
 */
export const fileSyscall = local.action({
  args: { syscall: v.union(v.literal("handle"), v.literal("audit")) },
  handler: async (_, { syscall }): Promise<string | null> => {
    const asyncSyscall: unknown = Reflect.get(Reflect.get(globalThis, "Convex"), "asyncSyscall");
    if (typeof asyncSyscall !== "function") return "no asyncSyscall";
    return String(
      await Reflect.apply(
        asyncSyscall,
        undefined,
        syscall === "handle"
          ? [
              "1.0/createFunctionHandle",
              JSON.stringify({ functionReference: "attachments:attach" }),
            ]
          : ["1.0/auditLog", JSON.stringify({ body: { event: "fileSyscall" } })],
      ),
    );
  },
});

/** A device-only mutation's convex/server `signJwt`, which no device can sign: {@link Jwt}. */
export const fileSigned = local.mutation({
  args: {},
  handler: async (): Promise<string> =>
    await signJwt({ claims: { sub: "device", aud: "device" }, expiresInSeconds: 60 }),
});

export const fileAttached = local.action({
  args: { run: v.string(), n: v.number(), bytes: v.bytes() },
  handler: async (ctx, { run, n, bytes }): Promise<GenericId<"_storage">> => {
    const file = await ctx.storage.store(new Blob([bytes]));
    await ctx.runMutation(attach, { run, n, file });
    return file;
  },
});

/**
 * A file of `bytes` bytes whose every page carries `salt`, so files of one size are files of
 * their own content.
 */
export const fileSalted = local.action({
  args: { bytes: v.number(), salt: v.string() },
  handler: async (ctx, { bytes, salt }): Promise<GenericId<"_storage">> => {
    const page = new Blob([`convex-embedded ${salt} `.padEnd(4096, ".")]);
    const parts = Array.from({ length: Math.floor(bytes / page.size) }, () => page);
    parts.push(page.slice(0, bytes % page.size));
    return await ctx.storage.store(new Blob(parts));
  },
});

/** The lowercase hex SHA-256 of the bytes the device holds of `id`, or `null` while it holds none. */
export const fileDigest = local.action({
  args: { id: v.id("_storage") },
  handler: async (ctx, { id }): Promise<string | null> => {
    const blob = await ctx.storage.get(id);
    if (blob === null) return null;
    const digest = await crypto.subtle.digest("SHA-256", await blob.arrayBuffer());
    return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join(
      "",
    );
  },
});

/**
 * Each file of `run`'s attachments and its digest, or the code its read was refused with, caught:
 * a device-only query that answers a pending file's refusal as a value (`bench/stored.ts`).
 */
export const caughtFiles = local.query({
  args: { run: v.string() },
  handler: async (
    ctx,
    { run },
  ): Promise<{ n: number; sha256: string | null; caught?: string }[]> => {
    const rows = await ctx.db
      .query("attachments")
      .withIndex("by_run", (q) => q.eq("run", run))
      .collect();
    const answered: { n: number; sha256: string | null; caught?: string }[] = [];
    for (const { n, file } of rows) {
      if (file === undefined) continue;
      try {
        answered.push({ n, sha256: (await ctx.db.system.get(file))?.sha256 ?? null });
      } catch (error) {
        const code =
          error instanceof ConvexError
            ? String(Reflect.get(Object(error.data), "code"))
            : String(error);
        answered.push({ n, sha256: null, caught: code });
      }
    }
    return answered;
  },
});

/**
 * A note's plain text, or the code its read was refused with, caught: a device-only query that
 * answers a manifest-only collaborative field's refusal as a value (`bench/unread.ts`).
 */
export const caughtText = local.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }): Promise<{ text: string | null; caught?: string }> => {
    try {
      return { text: (await ctx.db.get(id))?.plain ?? null };
    } catch (error) {
      const code =
        error instanceof ConvexError
          ? String(Reflect.get(Object(error.data), "code"))
          : String(error);
      return { text: null, caught: code };
    }
  },
});

/**
 * Card `n`'s note, `null` when it has none: a device-only query of an optional collaborative
 * field no write set, which answers absent rather than loading (`bench/unread.ts`).
 */
export const cardNote = local.query({
  args: { n: v.number() },
  handler: async (ctx, { n }): Promise<{ note: string | null } | null> => {
    const card = await ctx.db
      .query("cards")
      .withIndex("by_n", (q) => q.eq("n", n))
      .first();
    return card === null ? null : { note: card.note ?? null };
  },
});

const systemTable = v.union(v.literal("_storage"), v.literal("_scheduled_functions"));
const order = v.union(v.literal("asc"), v.literal("desc"));

/** A page of the system table `table`, by id or by creation time
 * (docs/spec/runtime/dispatch.yaml, Systems). */
export const systemPage = local.query({
  args: { table: systemTable, order, byId: v.boolean(), paginationOpts: paginationOptsValidator },
  handler: (ctx, args) => {
    const rows = ctx.db.system.query(args.table);
    const walked = args.byId ? rows.withIndex("by_id") : rows;
    return walked.order(args.order).paginate(args.paginationOpts);
  },
});

/** Every row of the system table `table`, collected. */
export const systemRows = local.query({
  args: { table: systemTable, order },
  handler: (ctx, args) => ctx.db.system.query(args.table).order(args.order).collect(),
});

/** The stored files by id from `from` on, or past it where `past`: a string of any length. */
export const systemFrom = local.query({
  handler: (ctx, { from, past }: { from: GenericId<"_storage">; past: boolean }) =>
    ctx.db.system
      .query("_storage")
      .withIndex("by_id", (q) => (past ? q.gt("_id", from) : q.gte("_id", from)))
      .collect(),
});

/**
 * Schedules a job and stores a file, cancels `job` and deletes `file` where given, then walks each
 * system table in pages of one row, the files again by id, answering what it added and the rows of
 * every page.
 */
export const systemStaged = local.mutation({
  args: { job: v.optional(v.id("_scheduled_functions")), file: v.optional(v.id("_storage")) },
  handler: async (ctx, old) => {
    const added = await ctx.scheduler.runAfter(31_536_000_000, "local/jobs:jobNoop", {});
    const stored = await ctx.storage.store(new Blob(["staged"]));
    if (old.job !== undefined) await ctx.scheduler.cancel(old.job);
    if (old.file !== undefined) await ctx.storage.delete(old.file);
    const jobs = [];
    const files = [];
    let cursor: string | null = null;
    let isDone = false;
    while (!isDone) {
      const page = await ctx.db.system
        .query("_scheduled_functions")
        .paginate({ numItems: 1, cursor });
      jobs.push(...page.page);
      ({ continueCursor: cursor, isDone } = page);
    }
    cursor = null;
    isDone = false;
    while (!isDone) {
      const page = await ctx.db.system.query("_storage").paginate({ numItems: 1, cursor });
      files.push(...page.page);
      ({ continueCursor: cursor, isDone } = page);
    }
    const byId = [];
    cursor = null;
    isDone = false;
    while (!isDone) {
      const page = await ctx.db.system
        .query("_storage")
        .withIndex("by_id")
        .order("desc")
        .paginate({ numItems: 1, cursor });
      byId.push(...page.page);
      ({ continueCursor: cursor, isDone } = page);
    }
    return { added, stored, jobs, files, byId };
  },
});

/** A year out, so a scheduled job stays pending for the whole of a gate. */
const FAR = 31_536_000_000;

/** Schedules `n` jobs, then walks them in pages of ten. */
export const systemMany = local.mutation({
  args: { n: v.number() },
  handler: async (ctx, { n }): Promise<number> => {
    for (let at = 0; at < n; at += 1) {
      await ctx.scheduler.runAfter(FAR, "local/jobs:jobNoop", {});
    }
    let rows = 0;
    let cursor: string | null = null;
    let isDone = false;
    while (!isDone) {
      const page = await ctx.db.system
        .query("_scheduled_functions")
        .paginate({ numItems: 10, cursor });
      rows += page.page.length;
      ({ continueCursor: cursor, isDone } = page);
    }
    return rows;
  },
});

/**
 * Schedules a job and stores a file beside the stored `job` and `file`, then walks each system
 * table: at the walk's first row it adds one more, and cancels the staged job or deletes both
 * files. Answers the rows each open walk yielded, and those a query opened after it reads.
 */
export const systemOpen = local.mutation({
  args: { job: v.id("_scheduled_functions"), file: v.id("_storage") },
  handler: async (ctx, stored) => {
    const schedule = () => ctx.scheduler.runAfter(FAR, "local/jobs:jobNoop", {});
    const job = await schedule();
    const file = await ctx.storage.store(new Blob(["staged"]));
    const jobs = [];
    for await (const row of ctx.db.system.query("_scheduled_functions")) {
      if (jobs.push(row) === 1) {
        await schedule();
        await ctx.scheduler.cancel(job);
      }
    }
    const files = [];
    for await (const row of ctx.db.system.query("_storage")) {
      if (files.push(row) === 1) {
        await ctx.storage.store(new Blob(["added"]));
        await ctx.storage.delete(stored.file);
        await ctx.storage.delete(file);
      }
    }
    return {
      jobs,
      files,
      jobsAfter: await ctx.db.system.query("_scheduled_functions").collect(),
      filesAfter: await ctx.db.system.query("_storage").collect(),
    };
  },
});

/** A system table Convex does not have: a page and a collect of it, and a read of an index. */
export const systemUnknown = local.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) => {
    // @ts-expect-error: a table Convex does not have.
    const unknown = () => ctx.db.system.query("_unknown");
    return {
      page: await unknown().paginate(paginationOpts),
      rows: await unknown().order("desc").collect(),
      indexed: await unknown().withIndex("by_id").collect().then(String, String),
    };
  },
});
