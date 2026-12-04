/**
 * Lane 6's component gate on a preview (build2.md §7, T1 to T3): a bench settle module shaped as
 * the generated one, over notes whose `body` the chunked field renders. A push is one stale query
 * (the row's value and the component's `check`) and one `log`; a settle one stale query (the
 * component's `driving` and the jobs it names) and, unless it exits, one `fold`. Each logs what
 * the gate counts: `chunk-check` the documents and bytes a check read net of the row, `chunk-fold`
 * the records a fold settled, `chunk-exit` why a job exited.
 */
import {
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
  internalMutationGeneric,
  internalQueryGeneric,
  type DataModelFromSchemaDefinition,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type MutationBuilder,
  type QueryBuilder,
} from "convex/server";
import { type Value, v } from "convex/values";

import { components } from "./mount";
import { KINDS, type Named, decodeNamed } from "../chunkkinds";
import schema from "./schema";
import type { Driving } from "../../../src/component/chunked/answer";
import { Chain } from "../../../src/component/chunked/chain";
import type { Further } from "../../../src/component/chunked/further";
import { Head } from "../../../src/component/chunked/head";
import { Heads } from "../../../src/server/heads";
import { Paged } from "../../../src/server/paged";
import { type Logged, Records, writerTie } from "../../../src/component/chunked/records";
import { type Snap, Snapshot } from "../../../src/component/chunked/snapshot";
import { type Version, digest, versionValidator } from "../../../src/component/chunked/version";
import type { Doc } from "../../../src/component/server";
import { Addressed } from "../../../src/component/chunked/addressed";
import { Schema } from "../../../src/sequence/schema";
import { Values } from "../../../src/sequence/values";

type Model = DataModelFromSchemaDefinition<typeof schema>;
const mutation: MutationBuilder<Model, "public"> = mutationGeneric;
const query: QueryBuilder<Model, "public"> = queryGeneric;
const internalMutation: MutationBuilder<Model, "internal"> = internalMutationGeneric;
const internalQuery: QueryBuilder<Model, "internal"> = internalQueryGeneric;

const SETTLE = makeFunctionReference<"mutation", { field: string }, null>("chunked:settle");
const STALE = makeFunctionReference<
  "query",
  { note: string; writer: string; ops: ArrayBuffer[]; whole: boolean },
  { value: Value; named: Named; snap: Snap; at: bigint }
>("chunked:stale");
const FURTHER = makeFunctionReference<
  "query",
  { field: string; incs: number[]; version: Version },
  Doc<"chunkBodies">[] | null
>("chunked:further");
const DRIVING = makeFunctionReference<
  "query",
  { field: string; job: string },
  { exit?: string; at: bigint; why?: string }
>("chunked:driving");
const CODE = { code: "component", digest: "chunked" };
const TABLE = "chunkNotes";

/** `run`'s notes of `kind`, each its kind's empty value. */
export const create = mutation({
  args: { run: v.string(), count: v.number(), kind: v.optional(v.string()) },
  handler: async (ctx, { run, count, kind }) => {
    const named = decodeNamed(kind ?? "text") ?? "text";
    const body = Schema.empty(KINDS[named]) ?? null;
    const ids: string[] = [];
    for (let n = 0; n < count; n += 1)
      ids.push(await ctx.db.insert(TABLE, { run, kind: named, body }));
    return ids;
  },
});

/** A note's value and its kind's name, a missing note's text empty. */
const body = async (
  ctx: GenericQueryCtx<Model>,
  note: string,
): Promise<{ value: Value; named: Named }> => {
  const id = ctx.db.normalizeId(TABLE, note);
  const doc = id === null ? null : await ctx.db.get(id);
  const named = decodeNamed(doc?.kind ?? "text") ?? "text";
  const value: Value = doc?.body ?? Schema.empty(KINDS[named]) ?? null;
  return { value, named };
};

/** The size a fold's log line reports of a value: a text's chars, any other kind's bytes. */
const size = (value: Value): number =>
  typeof value === "string" ? value.length : Values.encode(value).length;

/** A device's view of `note`: its value and every chunk, with the writer's own unfolded rows. */
export const view = query({
  args: { note: v.string(), writer: v.string() },
  handler: async (ctx, { note, writer }) => {
    const { value, named } = await body(ctx, note);
    const snap = await ctx.runQuery(components.embedded.chunks.check, {
      field: note,
      kind: KINDS[named],
      writer,
      digest: "",
      ops: [],
    });
    return { value, named, snap };
  },
});

export const stale = internalQuery({
  args: { note: v.string(), writer: v.string(), ops: v.array(v.bytes()), whole: v.boolean() },
  handler: async (ctx, { note, writer, ops, whole }) => {
    const { value, named } = await body(ctx, note);
    const before = await ctx.meta.getTransactionMetrics();
    const snap = await ctx.runQuery(components.embedded.chunks.check, {
      field: note,
      kind: KINDS[named],
      writer,
      digest: digest(value),
      ops,
      whole,
    });
    const after = await ctx.meta.getTransactionMetrics();
    let rowBytes = 0;
    for (const row of snap.rows)
      if (row.records instanceof ArrayBuffer) rowBytes += row.records.byteLength;
    console.log(
      "chunk-check",
      after.documentsRead.used - before.documentsRead.used,
      after.bytesRead.used - before.bytesRead.used,
      snap.rows.length,
      snap.bodies.length,
      rowBytes,
    );
    return { value, named, snap, at: ctx.meta.getSnapshotTs() };
  },
});

export const further = internalQuery({
  args: { field: v.string(), incs: v.array(v.number()), version: versionValidator() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.chunks.bodies, args),
});

/** One device call of `records` on `note`, numbered from `counter`. */
export const push = mutation({
  args: {
    note: v.string(),
    writer: v.string(),
    counter: v.number(),
    records: v.array(v.bytes()),
  },
  handler: async (ctx, { note, writer, counter, records }) => {
    const admitted =
      (await ctx.runQuery(components.embedded.chunks.admitted, { writer })) ?? undefined;
    const further: Further = {
      bodies: async (field, incs, version) =>
        (await ctx.runQuery(
          FURTHER,
          { field, incs: [...incs], version },
          { useStaleSnapshot: true },
        )) ?? undefined,
    };
    const judge = async (whole: boolean) => {
      const args = { note, writer, ops: records, whole };
      let checked = await ctx.runQuery(STALE, args, { useStaleSnapshot: true });
      if (await new Snapshot(checked.snap).behind(writer, admitted)) {
        console.log("chunk-behind");
        checked = await ctx.runQuery(STALE, args);
      }
      const { value, named, snap } = checked;
      const kind = KINDS[named];
      const asked = { field: note, kind, writer, digest: digest(value), ops: records };
      const head = await Head.open(snap, asked, kind, value, further);
      const logged: Logged[] = [];
      const verdicts: string[] = [];
      for (const [at, bytes] of records.entries()) {
        const verdict = await head.verdict(
          counter + at,
          Addressed.decode(new Uint8Array(bytes), writerTie(writer)),
          (argument) => argument,
        );
        if (verdict.kind === "refused") verdicts.push(verdict.code);
        else {
          verdicts.push(verdict.kind);
          logged.push(verdict.logged);
        }
      }
      return { head, logged, verdicts };
    };
    const stale = await judge(false).catch((error: unknown) => {
      if (Heads.unread(error)) return undefined;
      throw error;
    });
    const { head, logged, verdicts } = stale ?? (await judge(true));
    const first = logged[0];
    const last = logged[logged.length - 1];
    if (first === undefined || last === undefined) return verdicts;
    const wake = await ctx.scheduler.runAfter(0, SETTLE, { field: note });
    await ctx.runMutation(components.embedded.chunks.log, {
      writer,
      rows: Paged.encode([
        {
          field: note,
          rowId: note,
          records: stored(new Records(logged).encode(writer)),
          last: last.counter,
          seq: first.counter + 1,
          wake,
        },
      ]),
      forget: [],
      deployed: head.counter,
    });
    return verdicts;
  },
});

const live = async (ctx: GenericQueryCtx<Model>, named: string | undefined): Promise<boolean> => {
  const id = named === undefined ? null : ctx.db.system.normalizeId("_scheduled_functions", named);
  const scheduled = id === null ? null : await ctx.db.system.get("_scheduled_functions", id);
  return scheduled?.state.kind === "pending" || scheduled?.state.kind === "inProgress";
};

export const driving = internalQuery({
  args: { field: v.string(), job: v.string() },
  handler: async (ctx, { field, job }) => {
    const read: Driving = await ctx.runQuery(components.embedded.chunks.driving, { field });
    const named = [job, read.control?.job, read.oldest?.wake];
    const held = new Map<string, boolean>();
    for (const id of named) if (id !== undefined) held.set(id, await live(ctx, id));
    const decision = new Chain(CODE).decide(read, job, (id) => held.get(id) === true);
    const at = ctx.meta.getSnapshotTs();
    if (decision.kind === "exit") return { exit: decision.why, at };
    if (decision.kind === "behind") return { at, why: "behind" };
    const owns = read.control?.job === job;
    const why =
      read.control === undefined
        ? "unstarted"
        : owns
          ? "owner"
          : read.oldest?.wake === job
            ? "wake"
            : "orphan";
    return { at, why };
  },
});

const fold = async (ctx: GenericMutationCtx<Model>, field: string, job: string): Promise<void> => {
  const id = ctx.db.normalizeId(TABLE, field);
  const note = id === null ? null : await ctx.db.get(id);
  const link = await ctx.scheduler.runAfter(0, SETTLE, { field });
  const named = decodeNamed(note?.kind ?? "text") ?? "text";
  const asked = {
    field,
    table: TABLE,
    rowId: field,
    name: "body",
    kind: KINDS[named],
    ...(note === null ? {} : { value: note.body }),
    rest: 64,
    ...(note?.embedded === undefined ? {} : { entry: note.embedded }),
  };
  const before = await ctx.meta.getTransactionMetrics();
  const answer = await ctx
    .runMutation(components.embedded.chunks.fold, { ...asked, job: link })
    .catch(async (error: unknown) => {
      console.log("chunk-failed", job, String(error));
      await ctx.runMutation(components.embedded.chunks.narrow, { ...asked, ...CODE });
      return undefined;
    });
  if (answer === undefined) return;
  if (answer.kind === "folded" && id !== null && note !== null) {
    const component = await ctx.meta.getTransactionMetrics();
    await ctx.db.patch(id, { body: answer.value, embedded: answer.version });
    console.log(
      "chunk-fold",
      answer.records,
      answer.flipped,
      answer.more,
      component.bytesWritten.used - before.bytesWritten.used,
      component.documentsWritten.used - before.documentsWritten.used,
      size(answer.value),
    );
  } else if (answer.kind === "collected" && answer.more) console.log("chunk-collected");
  else {
    await ctx.scheduler.cancel(link);
    console.log("chunk-idle", answer.kind);
  }
};

/** A wake or a link of `field`: its stale decision, then its fold unless it exits. */
export const settle = internalMutation({
  args: { field: v.string() },
  handler: async (ctx, { field }) => {
    const job = (await ctx.meta.getRequestMetadata()).scheduledFunctionId;
    if (job === null) return null;
    let decided = await ctx.runQuery(DRIVING, { field, job }, { useStaleSnapshot: true });
    if (decided.why === "behind") {
      console.log("chunk-unseen");
      decided = await ctx.runQuery(DRIVING, { field, job });
    }
    if (decided.exit !== undefined) {
      console.log("chunk-exit", decided.exit);
      return null;
    }
    console.log("chunk-decide", decided.why ?? "?", ctx.meta.getSnapshotTs() - decided.at);
    await fold(ctx, field, job);
    return null;
  },
});

/** Whether every one of `notes` has no unfolded row, how many of the jobs that will fold them (each
 * control's owner and each oldest row's wake) are still pending or running, and each body: one
 * read a note, never a scan of the deployment's scheduled functions. */
export const settled = query({
  args: { notes: v.array(v.string()) },
  handler: async (ctx, { notes }) => {
    let running = 0;
    let unfolded = 0;
    const bodies: Value[] = [];
    for (const note of notes) {
      const read: Driving = await ctx.runQuery(components.embedded.chunks.driving, { field: note });
      if (read.oldest !== undefined) unfolded += 1;
      for (const job of [read.control?.job, read.oldest?.wake])
        if (await live(ctx, job)) running += 1;
      bodies.push((await body(ctx, note)).value);
    }
    return { unfolded, live: running, bodies };
  },
});

const stored = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;
