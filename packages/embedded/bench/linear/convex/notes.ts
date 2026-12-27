import { getAuthUserId } from "@convex-dev/auth/server";
import {
  componentsGeneric,
  type FunctionReference,
  makeFunctionReference,
  paginationOptsValidator,
} from "convex/server";
import { ConvexError, v } from "convex/values";

import { e } from "@estifanos-sh/convex-embedded/values";

import { Large } from "../large";
import { replicated, revisions } from "./_embedded/notes";

/**
 * How far `shout` lowers a scalar on the deployment: from plane 15 into plane 14, which no marker
 * a check types (`bench/checks.ts`, planes 15 and 16) ever holds.
 */
const SHIFT = 0x10000;
/** The line `write`, `retitle` and `edit` log once a record: the T1 gate counts V, the record's
 * reads of its row, from the `Calls.ROW` lines of its whole push (`calls.ts`). */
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

/** Convex Auth's `getSession`, untyped, so a call can hand it what its validator refuses. */
const getSession: FunctionReference<"query", "internal"> =
  componentsGeneric().auth.public.getSession;

/**
 * `id`'s `run` set to its caller's user as `getAuthUserId` reads it and whether a read of the
 * caller's session with an argument Convex Auth's validator refuses was served, which plain
 * Convex's never is (docs/spec/sync/auth/partitions.yaml, Principal); returns what it set.
 */
export const sessioned = replicated.mutation({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const sessionId = (await ctx.auth.getUserIdentity())?.subject;
    const served = await ctx.runQuery(getSession, { sessionId, extra: 1 }).then(
      () => "served",
      () => "refused",
    );
    const run = `${await getAuthUserId(ctx)} ${served}`;
    await ctx.db.patch(id, { run });
    return run;
  },
});

/**
 * A note of `run` inserted holding the rich text `text` and `items` list items, and, with `edit`,
 * that text typed at its start in the same call.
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
 * runtime sends the edit, logging `READ` once the record ran.
 */
export const write = replicated.mutation({
  args: { id: v.id("notes"), body: e.rich() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body });
    console.log(READ);
    return null;
  },
});

/** The note's plain text written whole, the collaborative text `drain-text` types into. */
export const retitle = replicated.mutation({
  args: { id: v.id("notes"), title: e.text() },
  handler: async (ctx, { id, title }) => {
    await ctx.db.patch(id, { plain: title });
    console.log(READ);
    return null;
  },
});

/**
 * `retitle` whose handler leaves the text unwritten once the note's `run` is `"locked"`: a device
 * that has not heard the lock writes the text, and the deployment's run of the same call does not.
 */
export const retitleOpen = replicated.mutation({
  args: { id: v.id("notes"), title: e.text() },
  handler: async (ctx, { id, title }) => {
    const note = await ctx.db.get(id);
    if (note?.run !== "locked") await ctx.db.patch(id, { plain: title });
    return null;
  },
});

/**
 * `retitle` whose handler writes the mark `[w0r1]` as `[W0R1]` once the note's `run` is `"loud"`:
 * a device that has not heard it writes the text as typed, and the deployment's run of the same
 * call writes other letters of the same length.
 */
export const retitleLoud = replicated.mutation({
  args: { id: v.id("notes"), title: e.text() },
  handler: async (ctx, { id, title }) => {
    const note = await ctx.db.get(id);
    const plain = note?.run === "loud" ? title.replace("[w0r1]", "[W0R1]") : title;
    await ctx.db.patch(id, { plain });
    return null;
  },
});

/**
 * `retitle` from a handler that also reads the note `other`: a device that was not handed `other`
 * cannot run it, so it forwards the call (docs/spec/fields/disclosure.yaml, Withheld).
 */
export const retitleWith = replicated.mutation({
  args: { id: v.id("notes"), title: e.text(), other: v.id("notes") },
  handler: async (ctx, { id, title, other }) => {
    if ((await ctx.db.get(other)) === null) throw new Error(`note ${other} not found`);
    await ctx.db.patch(id, { plain: title });
    return null;
  },
});

/** A note born with `title` from a handler that reads the note `other`, as {@link retitleWith}'s does. */
export const createWith = replicated.mutation({
  args: { title: e.text(), other: v.id("notes") },
  handler: async (ctx, { title, other }) => {
    if ((await ctx.db.get(other)) === null) throw new Error(`note ${other} not found`);
    return await ctx.db.insert("notes", { body: { text: "", marks: [] }, plain: title, doc: {} });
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

/** The row's `run` alone patched: a record writing no collaborative field. */
export const rerun = replicated.mutation({
  args: { id: v.id("notes"), run: v.string() },
  handler: async (ctx, { id, run }) => {
    await ctx.db.patch(id, { run });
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
    console.log(READ);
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

/**
 * Each retained revision of the note: its origin, its code, and the bytes of its rich text
 * after-image.
 */
export const revised = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const sizes: { origin: string; code: string | null; bytes: number }[] = [];
    for (let cursor: string | null = null, done = false; !done;) {
      const listed = await history.list(ctx, id, { numItems: 256, cursor });
      for (const revision of listed.page)
        sizes.push({
          origin: revision.origin,
          code: revision.code ?? null,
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
      if (Reflect.get(Object(Reflect.get(Object(error), "data")), "code") === "EMBEDDED_OFFLINE")
        return undefined;
      throw error;
    });
    const called = await ctx.meta.getFunctionMetadata();
    if (deployment?.name === "" || called.name !== "notes:text" || called.type !== "query")
      throw new ConvexError({ refused: "meta" });
    return (plain === true ? note?.plain : note?.body.text) ?? null;
  },
});

/** The first note of `run`, whole. */
export const first = replicated.query({
  args: { run: v.string() },
  handler: async (ctx, { run }) =>
    await ctx.db
      .query("notes")
      .withIndex("by_run", (q) => q.eq("run", run))
      .first(),
});

/** Note `id` with its plain text redacted: every field read, one collaborative value not its own. */
export const redacted = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    return note === null ? null : { ...note, plain: "redacted" };
  },
});

/**
 * Note `id` whole but for its plain text, an empty literal it never reads: equal to the held one
 * while that is empty.
 */
export const literal = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note === null) return null;
    const { _id, _creationTime, body, doc, run, at } = note;
    return {
      _id,
      _creationTime,
      body,
      doc,
      ...(run === undefined ? {} : { run }),
      ...(at === undefined ? {} : { at }),
      plain: "",
    };
  },
});

/**
 * Note `id` whole but for its plain text, an own getter answering an empty text that never reads
 * the note's: Convex writes the getter's value.
 */
export const getter = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note === null) return null;
    const { _id, _creationTime, body, doc, run, at } = note;
    return {
      _id,
      _creationTime,
      body,
      doc,
      ...(run === undefined ? {} : { run }),
      ...(at === undefined ? {} : { at }),
      get plain() {
        return "";
      },
    };
  },
});

/** Note `id` itself, its plain text's accessor replaced by a getter answering an empty text. */
export const replaced = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note === null) return null;
    Object.defineProperty(note, "plain", {
      enumerable: true,
      configurable: true,
      get() {
        return "";
      },
    });
    return note;
  },
});

/**
 * Note `id` as `literal` returns it, read while `Reflect.getOwnPropertyDescriptor` answers nothing
 * for a row: a built-in the application replaces never reaches the returned check, which reads it
 * as the shim loaded it (docs/spec/runtime/shim.yaml, Installed).
 */
export const installed = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const described = Reflect.getOwnPropertyDescriptor;
    Reflect.getOwnPropertyDescriptor = (target, key) =>
      described(target, "_id") === undefined ? described(target, key) : undefined;
    let note;
    try {
      note = await ctx.db.get(id);
    } finally {
      Reflect.getOwnPropertyDescriptor = described;
    }
    if (note === null) return null;
    const { _id, _creationTime, body, doc, run, at } = note;
    return {
      _id,
      _creationTime,
      body,
      doc,
      ...(run === undefined ? {} : { run }),
      ...(at === undefined ? {} : { at }),
      plain: "",
    };
  },
});

/**
 * Note `id` whole under `note`, its handler leaving `Object.hasOwn` answering `false` for a row's
 * `_creationTime`: a built-in the application replaces never reaches the returned check, which reads it as the shim
 * loaded it (docs/spec/runtime/shim.yaml, Installed).
 */
export const owned = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const own = Object.hasOwn;
    Object.hasOwn = (target, key) =>
      key === "_creationTime" && own(target, "_id") ? false : own(target, key);
    return { note: await ctx.db.get(id) };
  },
});

/**
 * Note `id` with a `doc` it never read, its handler leaving `Object.hasOwn` answering `false` for
 * a value holding `items`: the returned check still compares the note's `doc` as the shim loaded
 * the built-in, so the note is not returned (docs/spec/runtime/shim.yaml, Installed).
 */
export const disowned = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const own = Object.hasOwn;
    Object.hasOwn = (target, key) => (own(target, "items") ? false : own(target, key));
    const note = await ctx.db.get(id);
    return note === null ? null : { ...note, doc: { items: [{ n: 1 }] } };
  },
});

/**
 * Note `id` at another `_creationTime`, read while `Array.prototype.includes` answers `true` for `_creationTime`:
 * the note's `_creationTime` is still compared, so the note is not returned
 * (docs/spec/runtime/shim.yaml, Installed).
 */
export const included = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const includes = Array.prototype.includes;
    Array.prototype.includes = function (this: unknown[], item: unknown, from?: number) {
      return item === "_creationTime" || includes.call(this, item, from);
    };
    let note;
    try {
      note = await ctx.db.get(id);
    } finally {
      Array.prototype.includes = includes;
    }
    return note === null ? null : { ...note, _creationTime: 0 };
  },
});

/** Note `id` itself, its plain text's own accessor made non-enumerable: Convex omits the field. */
export const unlisted = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note === null) return null;
    Object.defineProperty(note, "plain", { enumerable: false });
    return note;
  },
});

/** Note `id` whole under `note`, read twice, its second copy's plain text a getter that throws. */
export const twice = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    const copy = await ctx.db.get(id);
    if (copy !== null)
      Object.defineProperty(copy, "plain", {
        enumerable: true,
        configurable: true,
        get() {
          throw new ConvexError({ refused: "copy" });
        },
      });
    return { note };
  },
});

/** A number beside a non-enumerable `_id` whose getter throws, over a read of note `id`. */
export const unnamed = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.get(id);
    const answer = { answer: 42 };
    Object.defineProperty(answer, "_id", {
      enumerable: false,
      get() {
        throw new ConvexError({ refused: "id" });
      },
    });
    return answer;
  },
});

/**
 * Note `id` under `note`, its run a getter answering the stored run on its first read and
 * `redacted` after, beside `reads`, the count of its reads when `reads` is read.
 */
export const flipped = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    let reads = 0;
    if (note !== null) {
      const { run } = note;
      Object.defineProperty(note, "run", {
        enumerable: true,
        configurable: true,
        get() {
          reads += 1;
          return reads === 1 ? run : "redacted";
        },
      });
    }
    return {
      note,
      get reads() {
        return reads;
      },
    };
  },
});

/** A copy of note `id` under `note`, beside a getter `redact` that deletes the copy's body. */
export const pruned = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    const copy = note === null ? null : { ...note };
    return {
      note: copy,
      get redact() {
        if (copy !== null) Reflect.deleteProperty(copy, "body");
        return true;
      },
    };
  },
});

/** Note `id` under `second`, after a getter `first` that deletes `second`. */
export const sibling = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    return {
      get first() {
        Reflect.deleteProperty(this, "second");
        return true;
      },
      second: note,
    };
  },
});

/** A proxy answering 2 for `answer` over a data property of 1, over a read of note `id`. */
export const proxied = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.get(id);
    return new Proxy(
      { answer: 1 },
      {
        get: (target, key, receiver) => (key === "answer" ? 2 : Reflect.get(target, key, receiver)),
      },
    );
  },
});

/** Bytes `[1]` under `a`, beside `b`, whose getter `c` rewrites them to `[2]`, over note `id`. */
export const bytes = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.get(id);
    const held = new Uint8Array([1]);
    return {
      a: held.buffer,
      b: {
        get c() {
          held[0] = 2;
          return true;
        },
      },
    };
  },
});

/** An application's bytes whose own `slice` answers none. */
class Unsliced extends ArrayBuffer {
  override slice(): ArrayBuffer {
    return new ArrayBuffer(0);
  }
}

/** Two zero bytes of an `ArrayBuffer` subclass under `a`, over note `id`. */
export const subclassed = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    await ctx.db.get(id);
    return { a: new Unsliced(2) };
  },
});

/** Note `id` whole, under `note`. */
export const boxed = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => ({ note: await ctx.db.get(id) }),
});

/** `boxed`'s value, returned by a nested call. */
export const nested = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }): Promise<unknown> =>
    await ctx.runQuery(makeFunctionReference<"query">("notes:boxed"), { id }),
});

/** Note `id` whole under `note`, beside an undefined `extra` that Convex omits. */
export const wrapped = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => ({ note: await ctx.db.get(id), extra: undefined }),
});

/** Note `id` whole, its plain text assigned an empty literal it never read. */
export const assigned = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note !== null) note.plain = "";
    return note;
  },
});

/** Note `id` with its plain text read and then deleted from the row. */
export const dropped = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    if (note === null || note.plain === undefined) return note;
    Reflect.deleteProperty(note, "plain");
    return note;
  },
});

/** Note `id` whole, what a device's store holds of it. */
export const whole = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => await ctx.db.get(id),
});

/** Note `id` whole until its `run` is `"closed"`, then null: a reader the application removed. */
export const wholeOpen = replicated.query({
  args: { id: v.id("notes") },
  handler: async (ctx, { id }) => {
    const note = await ctx.db.get(id);
    return note?.run === "closed" ? null : note;
  },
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

/** The note's plain text written, and `other`'s run moved: a plain write of another row. */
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

export const experimental_reuseContext = true;
