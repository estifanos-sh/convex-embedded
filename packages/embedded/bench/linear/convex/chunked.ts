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
import { v } from "convex/values";

import { components } from "./mount";
import schema from "./schema";
import type { Driving } from "../../../src/component/chunked/answer";
import { Chain } from "../../../src/component/chunked/chain";
import { Check, type Further, Head } from "../../../src/component/chunked/check";
import { type Logged, Records } from "../../../src/component/chunked/records";
import type { Snap } from "../../../src/component/chunked/snapshot";
import { type Version, Versions, versionValidator } from "../../../src/component/chunked/version";
import type { Doc } from "../../../src/component/server";
import { EmbeddedInvariantError } from "../../../src/lib/error";
import { Row } from "../../../src/sequence/chunk/op";

type Model = DataModelFromSchemaDefinition<typeof schema>;
const mutation: MutationBuilder<Model, "public"> = mutationGeneric;
const query: QueryBuilder<Model, "public"> = queryGeneric;
const internalMutation: MutationBuilder<Model, "internal"> = internalMutationGeneric;
const internalQuery: QueryBuilder<Model, "internal"> = internalQueryGeneric;

const SETTLE = makeFunctionReference<"mutation", { field: string }, null>("chunked:settle");
const STALE = makeFunctionReference<
  "query",
  { note: string; writer: string; ops: ArrayBuffer[]; whole: boolean },
  { value: string; snap: Snap; at: bigint }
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

/** `run`'s notes, each an empty body. */
export const create = mutation({
  args: { run: v.string(), count: v.number() },
  handler: async (ctx, { run, count }) => {
    const ids: string[] = [];
    for (let n = 0; n < count; n += 1) ids.push(await ctx.db.insert(TABLE, { run, body: "" }));
    return ids;
  },
});

const body = async (ctx: GenericQueryCtx<Model>, note: string): Promise<string> => {
  const id = ctx.db.normalizeId(TABLE, note);
  return (id === null ? null : await ctx.db.get(id))?.body ?? "";
};

/** A device's view of `note`: its value and every chunk, with the writer's own unfolded rows. */
export const view = query({
  args: { note: v.string(), writer: v.string() },
  handler: async (ctx, { note, writer }) => {
    const value = await body(ctx, note);
    const snap = await ctx.runQuery(components.embedded.chunks.check, {
      field: note,
      writer,
      digest: "",
      ops: [],
    });
    return { value, snap };
  },
});

export const stale = internalQuery({
  args: { note: v.string(), writer: v.string(), ops: v.array(v.bytes()), whole: v.boolean() },
  handler: async (ctx, { note, writer, ops, whole }) => {
    const value = await body(ctx, note);
    const before = await ctx.meta.getTransactionMetrics();
    const snap = await ctx.runQuery(components.embedded.chunks.check, {
      field: note,
      writer,
      digest: Versions.digest(value),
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
    return { value, snap, at: ctx.meta.getSnapshotTs() };
  },
});

export const further = internalQuery({
  args: { field: v.string(), incs: v.array(v.number()), version: versionValidator },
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
      if (await Check.behind(checked.snap, writer, admitted)) {
        console.log("chunk-behind");
        checked = await ctx.runQuery(STALE, args);
      }
      const { value, snap } = checked;
      const asked = { field: note, writer, digest: Versions.digest(value), ops: records };
      const head = await Head.open(snap, asked, value, further);
      const logged: Logged[] = [];
      const verdicts: string[] = [];
      for (const [at, bytes] of records.entries()) {
        const verdict = await head.verdict(
          counter + at,
          Row.decode(new Uint8Array(bytes)).ops,
          (argument) => argument,
        );
        if (verdict.kind === "unread") return undefined;
        if (verdict.kind === "refused") verdicts.push(verdict.code);
        else {
          verdicts.push(verdict.kind);
          logged.push(verdict.logged);
        }
      }
      return { head, logged, verdicts };
    };
    const judged = (await judge(false)) ?? (await judge(true));
    if (judged === undefined) throw new EmbeddedInvariantError("chunked: a whole S unread");
    const { head, logged, verdicts } = judged;
    const first = logged[0];
    const last = logged[logged.length - 1];
    if (first === undefined || last === undefined) return verdicts;
    const wake = await ctx.scheduler.runAfter(0, SETTLE, { field: note });
    await ctx.runMutation(components.embedded.chunks.log, {
      writer,
      rows: [
        {
          field: note,
          table: TABLE,
          records: stored(new Records(logged).encode()),
          counter: first.counter,
          last: last.counter,
          wake,
        },
      ],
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
    const decision = Chain.decide(read, job, (id) => held.get(id) === true, CODE);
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
  const asked = {
    field,
    table: TABLE,
    rowId: field,
    name: "body",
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
      answer.value.length,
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

/** Whether every one of `notes` has no unfolded row, the settles scheduled since `since` still
 * pending or running, and each body. */
export const settled = query({
  args: { notes: v.array(v.string()), since: v.number() },
  handler: async (ctx, { notes, since }) => {
    let live = 0;
    for await (const job of ctx.db.system
      .query("_scheduled_functions")
      .withIndex("by_creation_time", (q) => q.gte("_creationTime", since)))
      if (
        job.name.endsWith("chunked.js:settle") &&
        (job.state.kind === "pending" || job.state.kind === "inProgress")
      )
        live += 1;
    const bodies: string[] = [];
    let unfolded = 0;
    for (const note of notes) {
      const read = await ctx.runQuery(components.embedded.chunks.driving, { field: note });
      if (read.oldest !== undefined) unfolded += 1;
      bodies.push(await body(ctx, note));
    }
    return { unfolded, live, bodies };
  },
});

const stored = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;
