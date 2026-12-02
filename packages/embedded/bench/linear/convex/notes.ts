import { makeFunctionReference, paginationOptsValidator } from "convex/server";
import { ConvexError, v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { Large } from "../large";
import { replicated, revisions } from "./_embedded/notes";

/**
 * How far `shout` lowers a scalar on the deployment: from plane 15 into plane 14, which no marker
 * a check types (`bench/checks.ts`, planes 15 and 16) ever holds.
 */
const SHIFT = 0x10000;
/** The line `write`, `retitle` and `edit` log: the documents and bytes their patch read, the plain value V. */
const READ = "embedded-bench-v";
/** The `pad` rows a `heavy` keystroke reads on the deployment. */
const PAD = 4000;
const history = revisions("notes");
const removed = makeFunctionReference<"query", { run: string }, string[]>("notes:removals");

/** A note with an empty rich text and an empty list, which the field workloads then grow. */
export const create = replicated.mutation({
  args: {},
  handler: (ctx) => ctx.db.insert("notes", { body: { text: "", marks: [] }, plain: "", doc: {} }),
});

/**
 * A note of `run` inserted holding the rich text `text` and `items` list items, and, with `edit`,
 * that text typed at its start in the same call (`bench/core/src/scale/seeded.rs`).
 */
export const born = replicated.mutation({
  args: { run: v.string(), text: v.string(), items: v.number(), edit: v.optional(v.string()) },
  handler: async (ctx, { run, text, items, edit }) => {
    const id = await ctx.db.insert("notes", {
      body: { text, marks: [] },
      plain: "",
      doc: { items: Array.from({ length: items }, (_, n) => ({ n })) },
      run,
    });
    if (edit !== undefined) await ctx.db.patch(id, { body: { text: `${edit}${text}`, marks: [] } });
    return id;
  },
});

/**
 * The note's rich text written whole, as a write-through: the device computes the value and the
 * runtime sends the edit. The patch's own read of the row is the plain value V the T1 gate counts
 * apart from a check's cost, logged as `READ`.
 */
export const write = replicated.mutation({
  args: { id: v.id("notes"), body: e.rich() },
  handler: async (ctx, { id, body }) => {
    const before = await ctx.meta.getTransactionMetrics();
    await ctx.db.patch(id, { body });
    const after = await ctx.meta.getTransactionMetrics();
    console.log(
      READ,
      after.documentsRead.used - before.documentsRead.used,
      after.bytesRead.used - before.bytesRead.used,
    );
    return null;
  },
});

/** The note's plain text written whole, the collaborative text `drain-text` types into. */
export const retitle = replicated.mutation({
  args: { id: v.id("notes"), title: e.text() },
  handler: async (ctx, { id, title }) => {
    const before = await ctx.meta.getTransactionMetrics();
    await ctx.db.patch(id, { plain: title });
    const after = await ctx.meta.getTransactionMetrics();
    console.log(
      READ,
      after.documentsRead.used - before.documentsRead.used,
      after.bytesRead.used - before.bytesRead.used,
    );
    return null;
  },
});

/** Write a note's plain text whole: the `large` check's pastes. */
export const set = replicated.mutation({
  args: { id: v.id("notes"), plain: v.string() },
  handler: async (ctx, { id, plain }) => {
    await ctx.db.patch(id, { plain });
    return null;
  },
});

export const setRun = replicated.mutation({
  args: { id: v.id("notes"), plain: v.string(), run: v.string() },
  handler: async (ctx, { id, plain, run }) => {
    await ctx.db.patch(id, { plain, run });
    return null;
  },
});

/** `write` with the row's `run` patched too: a rich text's row-writing record. */
export const writeRun = replicated.mutation({
  args: { id: v.id("notes"), body: e.rich(), run: v.string() },
  handler: async (ctx, { id, body, run }) => {
    await ctx.db.patch(id, { body, run });
    return null;
  },
});

/** One keystroke: `text` typed at the end of the note's rich text, or its plain text. */
export const type = replicated.mutation({
  args: { id: v.id("notes"), text: v.string(), plain: v.optional(v.boolean()) },
  handler: async (ctx, { id, text, plain }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error(`note ${id} not found`);
    await ctx.db.patch(
      id,
      plain === true
        ? { plain: note.plain + text }
        : { body: { text: note.body.text + text, marks: note.body.marks } },
    );
    return null;
  },
});

/**
 * One keystroke into the rich text of `body` and one into each `watch` row of `strings`, in one
 * transaction (`bench/gap.ts`).
 */
export const keyed = replicated.mutation({
  args: {
    body: v.optional(v.id("notes")),
    strings: v.array(v.object({ run: v.string(), n: v.number() })),
    text: v.string(),
  },
  handler: async (ctx, { body, strings, text }) => {
    if (body !== undefined) {
      const note = await ctx.db.get(body);
      if (note === null) throw new Error(`note ${body} not found`);
      await ctx.db.patch(body, { body: { text: note.body.text + text, marks: note.body.marks } });
    }
    for (const { run, n } of strings) {
      const row = await ctx.db
        .query("watch")
        .withIndex("by_run", (q) => q.eq("run", run).eq("n", n))
        .unique();
      if (row === null) throw new Error(`watch row ${run}:${n} not found`);
      await ctx.db.patch(row._id, { body: row.body + text });
    }
    return null;
  },
});

/**
 * One keystroke anywhere: `remove` scalars at `pos` replaced by `text` in the note's rich text, or
 * its plain text (`plain`). Answers the text it wrote and the scalars it removed, so a device knows
 * what it showed.
 *
 * `mode` is how the product checks (`bench/checks.ts`) part the device's run from the
 * deployment's: each other than `type` reads its run's flag, which only the deployment holds.
 * Where it holds it, `shout` writes each typed scalar shifted by `SHIFT` (a value the device did
 * not write, so the outcome is Head), `fail` throws, and `heavy` reads `pad` rows first.
 * With `run` the handler finds its note by the run's index instead of its id (`found`).
 */
export const edit = replicated.mutation({
  args: {
    id: v.id("notes"),
    run: v.optional(v.string()),
    pos: v.number(),
    remove: v.number(),
    text: v.string(),
    mode: v.optional(
      v.union(v.literal("type"), v.literal("shout"), v.literal("fail"), v.literal("heavy")),
    ),
    plain: v.optional(v.boolean()),
  },
  handler: async (ctx, { id, run, pos, remove, text, mode, plain }) => {
    const before = await ctx.meta.getTransactionMetrics();
    const note =
      run === undefined
        ? await ctx.db.get(id)
        : await ctx.db
            .query("notes")
            .withIndex("by_run", (q) => q.eq("run", run))
            .first();
    if (note === null) throw new Error(`note ${id} not found`);
    // Convex's law for a snapshot: every row a run reads was committed at or before it.
    if (typeof note.at === "bigint" && note.at > ctx.meta.getSnapshotTs())
      throw new ConvexError({ refused: "snapshot" });
    const called = await ctx.meta.getFunctionMetadata();
    const request = await ctx.meta.getRequestMetadata();
    const metrics = await ctx.meta.getTransactionMetrics();
    if (
      called.name !== "notes:edit" ||
      called.componentPath !== "" ||
      called.type !== "mutation" ||
      called.visibility !== "public" ||
      request.requestId === "" ||
      request.scheduledFunctionId !== null ||
      metrics.documentsRead.used < 1
    )
      throw new ConvexError({ refused: "meta" });
    const flagged =
      mode !== undefined &&
      mode !== "type" &&
      note.run !== undefined &&
      (await ctx.db
        .query("flags")
        .withIndex("by_run", (q) => q.eq("run", note.run!))
        .first()) !== null;
    if (flagged && mode === "fail") throw new ConvexError({ refused: "fail" });
    if (flagged && mode === "heavy")
      await ctx.db
        .query("pad")
        .withIndex("by_run", (q) => q.eq("run", note.run!))
        .take(PAD);
    const written =
      flagged && mode === "shout"
        ? Array.from(text, (ch) => String.fromCodePoint(ch.codePointAt(0)! - SHIFT)).join("")
        : text;
    const chars = Array.from(plain === true ? note.plain : note.body.text);
    const removed = chars.splice(Math.min(pos, chars.length), remove, ...Array.from(written));
    const after = chars.join("");
    await ctx.db.patch(
      note._id,
      plain === true ? { plain: after } : { body: { text: after, marks: note.body.marks } },
    );
    const done = await ctx.meta.getTransactionMetrics();
    console.log(
      READ,
      done.documentsRead.used - before.documentsRead.used,
      done.bytesRead.used - before.bytesRead.used,
    );
    if (removed.length > 0 && note.run !== undefined)
      await ctx.db.insert("removals", { run: note.run, removed: removed.join("") });
    return { after, removed: removed.join("") };
  },
});

/** The run's flag, which the deployment holds and no device reads. */
export const flag = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    await ctx.db.insert("flags", { run });
    return null;
  },
});

/** Whether `run`'s flag was written: what the `forged` check reads of a refused record. */
export const flagged = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (await ctx.db
      .query("flags")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first()) !== null,
});

/** The note moved to `run`: it leaves every page of its old run's notes. */
export const move = replicated.mutation({
  args: { id: v.id("notes"), run: v.string() },
  handler: async (ctx, { id, run }) => {
    await ctx.db.patch(id, { run });
    return null;
  },
});

/** `count` rows of `pad` under `run`, from `from` on. */
export const pad = replicated.mutation({
  args: { run: v.string(), from: v.number(), count: v.number() },
  handler: async (ctx, { run, from, count }) => {
    for (let n = from; n < from + count; n += 1) await ctx.db.insert("pad", { run, n });
    return null;
  },
});

/**
 * The text of each rejected revision of the note, its rich text's or its plain text's: the
 * after-images its device archived.
 */
export const archive = replicated.query({
  args: { id: v.id("notes"), plain: v.optional(v.boolean()) },
  handler: async (ctx, { id, plain }) => {
    const texts: string[] = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, id, { numItems: 256, cursor });
      for (const revision of listed.page)
        if (revision.origin === "rejected")
          texts.push((plain === true ? revision.value?.plain : revision.value?.body.text) ?? "");
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return texts;
  },
});

/** Each retained revision of the note: its origin and the bytes of its rich text after-image. */
export const revised = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const sizes: { origin: string; bytes: number }[] = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, id, { numItems: 256, cursor });
      for (const revision of listed.page)
        sizes.push({
          origin: revision.origin,
          bytes: new TextEncoder().encode(revision.value?.body.text ?? "").length,
        });
      cursor = listed.continueCursor;
      done = listed.isDone;
    }
    return sizes;
  },
});

/** The note's rich text, or its plain text. */
export const text = replicated.query({
  args: { id: v.id("notes"), plain: v.optional(v.boolean()) },
  handler: async (ctx, { id, plain }) => {
    const note = await ctx.db.get(id);
    // A device that has not connected yet cannot know its deployment, and says so offline.
    const deployment = await ctx.meta.getDeploymentMetadata().catch((error: unknown) => {
      if (Reflect.get(Object(error), "code") === "EMBEDDED_OFFLINE") return undefined;
      throw error;
    });
    const called = await ctx.meta.getFunctionMetadata();
    if (deployment?.name === "" || called.name !== "notes:text" || called.type !== "query")
      throw new ConvexError({ refused: "meta" });
    return (plain === true ? note?.plain : note?.body.text) ?? null;
  },
});

/** The first note of `run`, whole (`bench/core/src/scale/seeded.rs`). */
export const first = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first(),
});

/** Note `id` whole, what a device's store holds of it. */
export const whole = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** The scalars the keystrokes of `run` removed, as the runs that stand removed them. */
export const removals = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    (
      await ctx.db
        .query("removals")
        .withIndex("by_run", (q) => q.eq("run", run))
        .collect()
    ).map((row) => row.removed),
});

/** One item appended to the note's list. */
export const append = replicated.mutation({
  args: { id: v.id("notes"), n: v.number() },
  handler: async (ctx, { id, n }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new Error(`note ${id} not found`);
    await ctx.db.patch(id, { doc: { items: [...(note.doc.items ?? []), { n }] } });
    return null;
  },
});

/** `count` empty notes under `run`, the notes one replication workload works on. */
export const seed = replicated.mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    // A fresh run holds no removals, read off the snapshot the mutation began on, under a budget.
    const earlier = await ctx.runQuery(
      removed,
      { run },
      { useStaleSnapshot: true, transactionLimits: { databaseQueries: 256 } },
    );
    if (earlier.length > 0) throw new ConvexError({ refused: "stale" });
    const ids = [];
    for (let at = 0; at < count; at += 1) {
      ids.push(
        await ctx.db.insert("notes", {
          body: { text: "", marks: [] },
          plain: "",
          doc: {},
          run,
          at: ctx.db.vars.commitTs,
        }),
      );
    }
    return ids;
  },
});

/** The notes of `run`, each with the length of its text, a page at a time. */
export const list = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return {
      ...result,
      page: result.page.map((note) => ({ _id: note._id, length: note.body.text.length })),
    };
  },
});

/**
 * The first note of `run` whole and the second's creation time alone: a run that reads a row it
 * does not return (`tailed`).
 */
export const pair = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) => {
    const [first, second] = await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .take(2);
    if (first === undefined || second === undefined) return null;
    return { row: first, other: second._creationTime };
  },
});

/** The notes of `run`, each by its plain text alone, a page at a time: its rich body never read. */
export const titled = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map(({ _id, plain }) => ({ _id, plain })) };
  },
});

/** The notes of `run`, each whole, a page at a time: the rows a device then writes offline. */
export const rows = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) =>
    await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts),
});

/** The ids of the notes of `run`, a page at a time: a list that reads no collaborative field. */
export const ids = replicated.query({
  args: { run: v.string(), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { run, paginationOpts }) => {
    const result = await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .paginate(paginationOpts);
    return { ...result, page: result.page.map((note) => note._id) };
  },
});

/**
 * `text` typed at the end of each of `ids`, one keystroke each, in one mutation: a caller passes
 * as many as one transaction's index ranges cover.
 */
export const typeAll = replicated.mutation({
  args: { ids: v.array(v.id("notes")), text: v.string() },
  handler: async (ctx, { ids, text }) => {
    for (const id of ids) {
      const note = await ctx.db.get(id);
      if (note === null) throw new Error(`note ${id} not found`);
      await ctx.db.patch(id, { body: { text: note.body.text + text, marks: note.body.marks } });
    }
    return null;
  },
});

/** The note `id` deleted, as a second client removes what a device is still typing into. */
export const remove = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.delete(id);
    return null;
  },
});

/** The note's plain text written, and `other`'s run moved: a plain write of another row (`bench/walker/fieldcut.ts`). */
export const beside = replicated.mutation({
  args: { id: v.id("notes"), plain: v.string(), other: v.id("notes"), run: v.string() },
  handler: async (ctx, { id, plain, other, run }) => {
    await ctx.db.patch(id, { plain });
    await ctx.db.patch(other, { run });
    return null;
  },
});

/** The note's run appended to its plain text, which only a read of its run's latest write gives. */
export const suffix = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note === null) throw new ConvexError({ refused: "gone" });
    await ctx.db.patch(id, { plain: `${note.plain}${note.run ?? ""}` });
    return null;
  },
});

/** The note's plain text written, and `drop`, another note, deleted. */
export const dropBeside = replicated.mutation({
  args: { id: v.id("notes"), plain: v.string(), drop: v.id("notes") },
  handler: async (ctx, { id, plain, drop }) => {
    await ctx.db.patch(id, { plain });
    await ctx.db.delete(drop);
    return null;
  },
});

/** An `adoptions` row of `run`, its columns empty, which `raw:large` writes past half a document. */
export const adoption = replicated.mutation({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db.insert("adoptions", { run, caption: { caption: "" }, items: [], members: [] }),
});

/** Row `id` whole. */
export const adopted = replicated.query({
  args: { id: v.id("adoptions") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** A device's edit of the column `shape` names, as `Large.next` spells it. */
export const adopt = replicated.mutation({
  args: { id: v.id("adoptions"), shape: v.string() },
  handler: async (ctx, { id, shape }) => {
    const large = Large.decode(shape);
    const row = await ctx.db.get(id);
    if (large === undefined || row === null) throw new ConvexError({ refused: "adopt" });
    if (large.column === "caption")
      await ctx.db.patch(id, { caption: { ...row.caption, note: "n" } });
    else if (large.column === "items") await ctx.db.patch(id, { items: [...row.items, [[1n]]] });
    else await ctx.db.patch(id, { members: [...row.members, "z"] });
    return null;
  },
});
