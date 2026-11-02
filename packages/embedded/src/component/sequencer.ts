import { type Infer, v } from "convex/values";
import { EmbeddedInvariantError } from "../lib/error";
import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { Writer as Codec } from "../lib/writer";
import { Writer } from "../sequence/id";
import { encodeHead, recordCommands } from "../sequence/op";
import { decodeRoots } from "../sequence/v2/roots";
import { api, internal } from "./_generated/api";
import type { Id } from "./_generated/dataModel";
import { Joins } from "./joins";
import { Meter } from "./meter";
import { Slice } from "./slice";
import {
  type Answered,
  answerValidator,
  enqueuedValidator,
  baseValidator,
  basesValidator,
  effectsValidator,
  errorValidator,
  pinAnswerValidator,
  pinValidator,
  type LinkedRead,
  linkedReadValidator,
  readValidator,
  type Refused,
  renderedRowsValidator,
  rowsValidator,
  stoodValidator,
} from "./sequenced/answers";
import { Base } from "./sequenced/base";
import type { Folded } from "./sequenced/branch";
import { Batch } from "./sequenced/batch";
import { Bytes } from "./sequenced/bytes";
import { Capabilities, capabilityValidator } from "./sequenced/capabilities";
import { envelopeValidator } from "./sequenced/claim";
import { Compile, type Written } from "./sequenced/compile";
import { deletedValidator, Detached } from "./sequenced/detached";
import { Driver, type Listing } from "./sequenced/driver";
import { Owed } from "./sequenced/owed";
import { Fields } from "./sequenced/fields";
import { Fieldwise } from "./sequenced/fieldwise";
import { Held } from "./sequenced/held";
import { Kinds } from "./sequenced/kinds";
import { Floors } from "./sequenced/floors";
import { Folds } from "./sequenced/folds";
import { Hosted } from "./sequenced/hosted";
import { type IdFields, idFieldsValidator, Lineage, namedValidator } from "./sequenced/lineage";
import { Insertions } from "./sequenced/insertions";
import { Log } from "./sequenced/log";
import { Rows } from "./sequenced/rows";
import { Owns } from "./sequenced/owns";
import { Pins } from "./sequenced/pins";
import { Rendered, type Shown } from "./sequenced/rendered";
import type { Lazy } from "./sequenced/rope";
import { Reads } from "./sequenced/reads";
import { Replicas } from "./sequenced/replicas";
import { Retention } from "./sequenced/retention";
import { handlesValidator, searchValidator } from "./sequenced/handles";
import { Search, settlementValidator } from "./sequenced/search";
import { Secret } from "./sequenced/secret";
import { versionFields } from "./sequenced/head";
import {
  placeValidator,
  shownValidator,
  runValidator,
  snapshotPageValidator,
} from "./sequenced/shown";
import { Snapshots, type Version } from "./sequenced/snapshots";
import { Store } from "./sequenced/store";
import { Sweeps } from "./sequenced/sweeps";
import { Texts } from "./sequenced/texts";
import { Tops } from "./sequenced/tops";
import { windowValidator } from "./sequenced/windowed";
import { unnamedValidator } from "./sequenced/unhosted";
import { Writes } from "./sequenced/writes";
import { Stamp } from "./stamp";
import {
  type Doc,
  internalAction,
  internalMutation,
  internalQuery,
  mutation,
  query,
  type QueryCtx,
} from "./server";
import type {
  Carried,
  Disclose,
  Feed,
  Install,
  Quiet,
} from "../../../../docs/spec/fields/feeds.yaml";
import type { Seeded } from "../../../../docs/spec/fields/base.yaml";
import type { Cursor } from "../../../../docs/spec/fields/cost.yaml";
import type { Pass as PassLaw, Settle, Swept } from "../../../../docs/spec/fields/floor.yaml";
import type { Lookup } from "../../../../docs/spec/fields/lineage.yaml";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import type { Head as HeadLaw, Reads as ReadsLaw } from "../../../../docs/spec/fields/merge.yaml";
import type {
  Driver as DriverLaw,
  Reject,
  Wake as WakeLaw,
} from "../../../../docs/spec/fields/sequencer.yaml";
import type { Run } from "../../../../docs/spec/mutations/replay.yaml";
import type { Marked } from "../../../../docs/spec/sync/drift.yaml";
import type { Based, Bound } from "../../../../docs/spec/mutations/admission.yaml";
import type { Install as InstallLaw } from "../../../../docs/spec/storage/fields/checkpoints.md";
import type {
  Absent,
  Capability,
  Receipt,
  Returned,
} from "../../../../docs/spec/fields/disclosure.yaml";
import type { Filter } from "../../../../docs/spec/search/versions.yaml";
import type { Ahead, Whole } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Ranged, Twice } from "../../../../docs/spec/storage/component/heads.md";
import type { Rerun } from "../../../../docs/spec/storage/component/rendered.md";

// The sequencer's functions: the push, the driver that places every
// field's queue in batches, the disclosure and feed, the snapshot, and a field's head, in one
// module, so one evaluated context serves every call the sequencer makes.

// The sequenced push: a device's batch runs each record's handler in the
// application, after `prepare` answers every record that does not run (a receipt, an acknowledged,
// out-of-order or clock-refused counter); `prepare` and `ahead` answer the base `B` each field
// reads, and `enqueue` compiles the record's writes against those same `B` (model A), decides
// merge, Head or none, and queues each field's write for its field's sequencer. The call's first
// read-ahead reads on the push's snapshot, so a batch placing or collecting what it read meets no
// push; what that read stands on and a batch or another push of the replica moves, the push reads
// in its own transaction (each record's settle, or `begin` when none ran).

/**
 * A device batch's records before their handlers run, in order: what each gets without
 * running (`admit`: a receipt, an acknowledged, out-of-order or clock-refused counter), and,
 * while the transaction holds room for one more record as costly as the costliest before it, its
 * answer holds the read ({@link Whole}) and its counted work the line ({@link Ahead}), the `B` of
 * every field of each row the admitted record's run reads, as it stands once the records before it
 * in the batch merged as they were authored, which is exactly the record rows each one's push
 * writes when it merges. A later
 * record's `B` holds only while every record before it merged; past one that did not, its handler
 * reads `ahead`. It reads only the fields the device names, at the seqs it names them, from
 * documents a later batch never rewrites and collects only once a floor passes them; a field the
 * device did not name stands at its head, which the run reads on the push's snapshot (`standing`) ({@link Run}) ({@link DriverLaw}).
 * A replica bound to another identity is answered without running ({@link Bound}), and an admitted
 * record is refused before any read unless its fields' capabilities hold ({@link Based}).
 */
export const prepare = query({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    root: v.string(),
    records: v.array(
      v.object({
        record: v.bytes(),
        push: envelopeValidator,
        rows: rowsValidator,
        bases: basesValidator,
      }),
    ),
  },
  returns: v.object({
    answers: v.array(v.union(v.null(), answerValidator)),
    reads: v.array(linkedReadValidator),
    /**
     * Each record's `B` reads by their stored pages, a read each, by its `bases`, and for any kind
     * but text their bytes, which its compile reads again.
     */
    pages: v.array(v.array(v.object({ pages: v.number(), bytes: v.optional(v.number()) }))),
    /** Each admitted record refused before its run ({@link Based}), by its place in `records`. */
    refused: v.array(v.object({ at: v.number(), error: errorValidator })),
  }),
  handler: async (ctx, { writer, identity, root, records }) => {
    await new Stamp(ctx.db).ensure();
    const claimed = records.map((pushed) => Replicas.claim(writer, pushed));
    const replicaId = records[0]?.push.replicaId ?? "";
    // Before any field or receipt exists there is no secret, and nothing to seal or hand out.
    const [secret, row] = await Promise.all([
      Secret.find(ctx.db),
      Replicas.row(ctx.db, new Writer(Bytes.of(writer)).hex),
    ]);
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const answers = (
      await Replicas.admit(
        ctx.db,
        row,
        await Replicas.binds(ctx.db, row, root, identity),
        (counter) => capabilities?.handle(replicaId, counter) ?? "",
        claimed,
      )
    ).map(({ answered, started }, at) => {
      const record = claimed[at]?.record;
      if (answered === undefined) return null;
      return capabilities === undefined || record === undefined
        ? answered
        : Replicas.follow(capabilities, identity, record, answered, started);
    });
    const base = new Base(ctx.db, secret, true);
    const refused: { at: number; error: Refused }[] = [];
    if (capabilities !== undefined)
      for (const [at, { bases }] of records.entries()) {
        const record = claimed[at]?.record;
        if (answers[at] !== null || record === undefined) continue;
        const error = Replicas.based(capabilities, identity, record, bases);
        if (error !== undefined) refused.push({ at, error });
      }
    const runs = refused[0]?.at ?? records.length;
    const author = new Writer(Bytes.of(writer));
    const meter = new Meter(ctx);
    const batch = new Map<string, Folded[]>();
    const reads: LinkedRead[] = [];
    const lineages = new Map<string, string>();
    let costliest: Partial<Usage> = {};
    let dearest = 0;
    let carried = DocumentSize.value({
      answers,
      reads,
      pages: records.map(({ bases }) => bases.map(() => ({ pages: 0, bytes: 0 }))),
      refused,
    });
    for (const [at, { rows, bases }] of records.entries()) {
      const record = claimed[at]?.record;
      if (answers[at] !== null || record === undefined || at >= runs) break;
      if (at > 0 && !(await meter.reserve(Meter.plus(Meter.STEP, costliest)))) break;
      if (at > 0 && base.worked + dearest > Slice.WORK) break;
      const worked = base.worked;
      const bound = new Map(bases.map(({ ref, base: seq }) => [ref, seq]));
      const reader = new Reads(ctx.db, base, author, bound, batch, lineages, undefined, {
        since: record.since,
        counter: record.counter,
      });
      const before = await meter.used();
      const read = await reader.read(rows);
      costliest = Meter.most(costliest, before, await meter.used());
      carried += DocumentSize.value(read);
      if (carried > LIMITS.functionResultBytes) break;
      reads.push(read);
      reader.merged(record, read);
      dearest = Math.max(dearest, base.worked - worked);
    }
    // The versions are immutable rows a batch only adds past these seqs: no batch meets this.
    const pages: { pages: number; bytes?: number }[][] = [];
    for (const [at, { bases }] of records.entries()) {
      const record = claimed[at]?.record;
      const commands = record === undefined ? 0 : recordCommands(record);
      const each: { pages: number; bytes?: number }[] = [];
      for (const { ref, base: seq } of bases)
        each.push(await base.tops(ref).reserve(seq, commands));
      pages.push(each);
    }
    return { answers, reads, pages, refused };
  },
});

const standingValidator = v.object({ ref: v.string(), seq: v.number() });

/**
 * The `B` of the collaborative fields of `rows` a record's handler reads: its writer, record and
 * bases as its replay carries them, or, from a run that joined its nested calls, as its join holds
 * them (`joins.ts`), each field's base read by its `fieldRef`.
 */
export const ahead = query({
  args: {
    rows: rowsValidator,
    from: v.union(
      v.object({
        writer: v.bytes(),
        bases: basesValidator,
        /** The record's `since` and own counter. */
        since: v.number(),
        counter: v.number(),
      }),
      v.object({ join: v.id("joins") }),
    ),
    /** Each unnamed field's head seq as the push's snapshot holds it (`standing`). */
    heads: v.array(standingValidator),
  },
  returns: readValidator,
  handler: async (ctx, { rows, from, heads }) => {
    await new Stamp(ctx.db).ensure();
    const lineages = new Map<string, string>();
    let replay;
    let bound: Map<string, number>;
    if ("join" in from) {
      replay = (await ctx.db.get(from.join))?.replay;
      if (replay === undefined)
        throw new EmbeddedInvariantError("A join read ahead holds no replay.");
      bound = await joined(ctx.db, from.join, rows, lineages);
    } else {
      replay = from;
      bound = new Map(from.bases.map(({ ref, base }) => [ref, base]));
    }
    const { writer, since, counter } = replay;
    return await new Reads(
      ctx.db,
      await Base.open(ctx.db),
      new Writer(Bytes.of(writer)),
      bound,
      new Map(),
      lineages,
      new Map(heads.map(({ ref, seq }) => [ref, seq])),
      { since, counter },
    ).read(rows);
  },
});

async function joined(
  db: QueryCtx["db"],
  join: Id<"joins">,
  rows: Infer<typeof rowsValidator>,
  lineages: Map<string, string>,
) {
  const found = await new Lineage(db).of(rows.map(({ table, rowId }) => ({ table, id: rowId })));
  const refs = rows.flatMap(({ table, rowId, fields }, at) => {
    const lineage = found[at] ?? rowId;
    lineages.set(`${table}\u0000${rowId}`, lineage);
    return fields.map(({ field }) => Lineage.ref(table, lineage, field));
  });
  return await Joins.fields(db, join, refs);
}

/** The fields of `rows` whose `B` the join holds, by `fieldRef`: those `standing` passes over. */
export const bound = query({
  args: { rows: rowsValidator, join: v.id("joins") },
  returns: v.array(v.string()),
  handler: async (ctx, { rows, join }) => [...(await joined(ctx.db, join, rows, new Map())).keys()],
});

/** The head seq of each field of `rows` but those `named`, on the push's snapshot ({@link ReadsLaw}). */
export const standing = query({
  args: { rows: rowsValidator, named: v.array(v.string()) },
  returns: v.array(standingValidator),
  handler: async (ctx, { rows, named }) => {
    const skipped = new Set(named);
    const lineages = await new Lineage(ctx.db).of(
      rows.map(({ table, rowId }) => ({ table, id: rowId })),
    );
    const refs = rows.flatMap(({ table, rowId, fields }, at) =>
      fields.map(({ field }) => Lineage.ref(table, lineages[at] ?? rowId, field)),
    );
    const fields = new Fields(ctx.db);
    const heads = await Promise.all(
      refs
        .filter((ref) => !skipped.has(ref))
        .map(async (ref) => ({ ref, head: await fields.row(ref) })),
    );
    return heads.flatMap(({ ref, head }) => (head === null ? [] : [{ ref, seq: head.seq }]));
  },
});

/**
 * The push of an admitted record: its run's writes compiled against the `B` each read (handed
 * over sealed), each field's write queued for its sequencer, but one its run starts, placed here,
 * and its receipt settled with what its run did besides (`effects`). It writes only the replica's
 * own rows and the fields it starts, and reads nothing another replica's push or a sequencer batch
 * writes, so pushes do not conflict, but for the oldest version each `B` its read-ahead read on the
 * push's snapshot stands on (`stood`, `Tops.stood`), which only a floor moving past it deletes; its
 * outcome is decided here, and each field's seq when its sequencer places it ({@link Seeded}).
 */
export const enqueue = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    record: v.bytes(),
    /** The root the replica was first minted as: the owner of every id prefix it inserts under. */
    root: v.string(),
    push: envelopeValidator,
    acked: v.number(),
    /** The lowest counter the replica's device still names pending, or the batch's first. */
    released: v.number(),
    /**
     * Whether to wake the sequencer: a call's first record to queue a write wakes it for every
     * record of the call, which commits with it.
     */
    wake: v.boolean(),
    writes: v.array(
      v.object({
        field: v.string(),
        kind: v.optional(v.any()),
        /** The row and name of the field, where its rendered value goes when this write starts it. */
        place: placeValidator,
        lineage: v.string(),
        /** The `B` its read handed over; absent for a field the run's insert starts. */
        base: v.optional(baseValidator),
        written: v.any(),
        windows: v.optional(v.array(windowValidator)),
        unnamed: v.optional(v.array(unnamedValidator)),
        /** Where a searched text's copy goes, for a field this write starts. */
        search: v.optional(searchValidator),
      }),
    ),
    effects: v.optional(effectsValidator),
    /** The rows the run made for the device's inserts, each under the id the replica minted. */
    inserted: v.array(
      v.object({ table: v.string(), id: v.string(), ordinal: v.number(), lineage: v.string() }),
    ),
    stood: stoodValidator,
    /** The app's search versions functions, which every placement of a searched text calls. */
    handles: v.optional(handlesValidator),
  },
  returns: enqueuedValidator,
  handler: async (ctx, args) => {
    await Stamp.admit(ctx);
    await Tops.stood(ctx.db, args.stood);
    const writer = Bytes.of(args.writer);
    const secret = Secret.open(ctx.db);
    const replicas = await Replicas.open(ctx.db, secret, args);
    if (!replicas.bound) throw Replicas.foreign();
    const follow = async (answered: Answered, started: readonly string[]) =>
      Replicas.follow(
        new Capabilities(await secret),
        args.identity,
        replicas.record,
        answered,
        started,
      );
    const answered = replicas.answer();
    if (answered !== undefined)
      return { ...(await follow(answered, replicas.started)), queued: false };
    const base = new Base(ctx.db, await secret);
    const hex = new Writer(writer).hex;
    await new Insertions(ctx.db).insert(args.inserted, replicas.record.counter, args.root);
    const fields = new Writes(ctx.db);
    const writes: Written[] = [];
    const started = new Map<string, (typeof args.writes)[number]>();
    for (const write of args.writes) {
      const { field, kind, place, base: read, written, windows, unnamed } = write;
      if (read === undefined) Compile.seed(kind, place, written);
      else base.verify(writer, field, read);
      let based = read ?? Base.empty(kind);
      if (read === undefined || read.token === "") {
        if ((await fields.row(field)) === null) started.set(field, write);
        else if (read !== undefined) {
          based = await base.zero(field, kind, writer, replicas.record);
          if ((based.folded ?? 0) > 0)
            throw new EmbeddedInvariantError(
              `sequencer: ${field} started under a read that folded none of its records`,
            );
        }
      }
      writes.push({ field, kind, base: based, written, windows, unnamed });
    }
    const compiled = await Compile.of(ctx, replicas.record, new Writer(writer), writes);
    const placed = new Set(compiled.queued.map(({ field }) => field));
    for (const { field, kind, place, search, lineage } of started.values())
      if (!placed.has(field)) await fields.start(field, kind, place, search, lineage);
    const merged = compiled.outcome === "merge";
    const decoder = new TextDecoder();
    const carried = new Set(replicas.record.fields.map(({ field }) => decoder.decode(field)));
    const heads =
      compiled.outcome === "head"
        ? compiled.queued
            .filter(({ field }) => !carried.has(field) && !started.has(field))
            .map(({ field, base }) => ({ field, seq: base }))
        : [];
    if (merged || compiled.outcome === "head")
      await Pins.follow(ctx.db, hex, [
        ...Replicas.followed(replicas.record, [...started.keys()]),
        ...heads,
      ]);
    // A moved release point rides the first queue row the sequencer places: the batch that places
    // it collects below it. A call that queues nothing for it leaves the point unmoved, for the
    // next that does to carry.
    const carrier = compiled.queued.findIndex((queued) => !started.has(queued.field));
    const released = carrier >= 0 && replicas.releases(args.released) ? args.released : undefined;
    // The writes are independent: each field's record and queue row, and the wake after them.
    const queue = compiled.queued.map(async (queued, at) => {
      const placing = {
        field: queued.field,
        writer: args.writer,
        hex,
        counter: replicas.record.counter,
        base: queued.base,
        clock: queued.clock,
        merged,
        changes: Bytes.buffer(queued.changes),
        removed: queued.removed,
        ...(queued.fixes === undefined ? {} : { fixes: queued.fixes }),
        ...(queued.pin === undefined ? {} : { pin: queued.pin }),
      };
      const record = await ctx.db.insert("records", placing);
      if (started.has(queued.field)) return placing;
      const entry = await ctx.db.insert("queue", {
        field: queued.field,
        record,
        hex,
        counter: replicas.record.counter,
        needs: queued.needs,
        ...(at === carrier && released !== undefined ? { released } : {}),
      });
      for (const { writer: named, clock } of queued.named ?? [])
        await ctx.db.insert("queueNames", { field: queued.field, writer: named, clock, entry });
      return undefined;
    });
    const jobs =
      args.wake && carrier >= 0
        ? [
            ctx.scheduler.runAfter(
              0,
              internal.sequencer.wake,
              args.handles === undefined ? {} : { handles: args.handles },
            ),
          ]
        : [];
    const [placings] = await Promise.all([Promise.all(queue), ...jobs]);
    const batch = new Batch(ctx, args.handles);
    for (const placing of placings) {
      const write = placing === undefined ? undefined : started.get(placing.field);
      if (placing === undefined || write === undefined) continue;
      await batch.start(
        Writes.empty(write.field, write.kind, write.place, write.search, write.lineage),
        placing,
      );
    }
    const starts = [...started.keys()];
    const settled = await replicas.settle(compiled.outcome, args.effects, undefined, heads, starts);
    return { ...(await follow(settled, starts)), queued: carrier >= 0 };
  },
});

/**
 * Settle a record whose handler threw, or that crossed a Convex limit alone: its counter is spent
 * and its receipt answers `outcome` with why, so its replica's later records are admitted in
 * order. Nothing is queued. A handler that threw read the `B` its read-ahead read on the push's
 * snapshot, whose oldest version it reads again (`stood`), as `enqueue` does.
 */
export const refuse = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    record: v.bytes(),
    /** The root the replica was first minted as, under which its first settle files its writer. */
    root: v.string(),
    push: envelopeValidator,
    acked: v.number(),
    error: errorValidator,
    stood: stoodValidator,
  },
  returns: answerValidator,
  handler: async (ctx, args) => {
    await Stamp.admit(ctx);
    await Tops.stood(ctx.db, args.stood);
    const replicas = await Replicas.open(ctx.db, Secret.open(ctx.db), args);
    const outcome = args.error.code === "EMBEDDED_REJECTED" ? "rejected" : "limitExceeded";
    return replicas.answer() ?? (await replicas.settle(outcome, undefined, args.error));
  },
});

/**
 * A replica's batch ends: its pins (`Pins`), as its push carries them, as many as the call holds
 * room for, each raising or releasing the replica's own or starting one a page disclosed the field
 * for, answered taken or refused in order, the device carrying the rest again. Beside them it reads
 * the replica's admission row, which the call's first read-ahead reads on the push's snapshot and
 * so outside its conflicts, so another push of the replica that settles a record still retries
 * this one, whose answers to the records that do not run stand on it; a push one of whose records
 * ran read it there, and calls this only for its pins. It writes only the replica's own pins.
 */
export const begin = mutation({
  args: {
    writer: v.bytes(),
    identity: v.optional(v.string()),
    pins: v.array(pinValidator),
    handles: v.optional(handlesValidator),
  },
  returns: v.array(pinAnswerValidator),
  handler: async (ctx, { writer, identity, pins, handles }) => {
    await Stamp.admit(ctx);
    const hex = new Writer(Bytes.of(writer)).hex;
    await Replicas.row(ctx.db, hex);
    await new Owed(ctx, handles).check();
    if (pins.length === 0) return [];
    return await Retention.apply(ctx, await Secret.find(ctx.db), hex, identity, pins, handles);
  },
});

/**
 * A push call its meter cut hands its fold on ({@link Cursor}) for the call's `records`, each its
 * counter and `since`, so the next call folds only its own records. It reads the call's record rows
 * and the cursor it continues, and writes the pages the fold changed.
 */
export const fold = mutation({
  args: {
    writer: v.bytes(),
    records: v.array(v.object({ counter: v.number(), since: v.number() })),
  },
  returns: v.null(),
  handler: async (ctx, { writer, records }) => {
    await Stamp.admit(ctx);
    await Folds.hand(ctx, new Writer(Bytes.of(writer)), records);
    return null;
  },
});

const LATER = Meter.plus(Meter.STEP, Meter.LINE);

/**
 * The floor pass of fields of any kind (`Retention.pass`), one transaction's events that may let
 * their floors move (pins released, a hold closed, a hosted mutation's writes) on fields no queued
 * record will move them for. A pass that finds a record queued, or a floor that would not move,
 * writes nothing to the field ({@link PassLaw}).
 */
export const floor = internalMutation({
  args: { fields: v.array(v.string()) },
  returns: v.null(),
  handler: async (ctx, { fields }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    const lined = new Meter(ctx, Meter.LINE);
    const sweeps = new Sweeps(ctx);
    const retention = new Retention(ctx, sweeps);
    for (const [at, field] of fields.entries()) {
      if (at > 0 && !(await lined.reserve(LATER))) {
        await Retention.wake(ctx, fields.slice(at));
        break;
      }
      const doc = await new Fields(ctx.db).row(field);
      if (doc !== null) await retention.pass(doc, at === 0 ? new Meter(ctx) : lined);
    }
    await sweeps.hand();
    return null;
  },
});

/** Have a field swept below the floor a batch or a fold moved or found it at (`Sweeps.owe`). */
export const owe = internalMutation({
  args: { field: v.string(), floor: v.number() },
  returns: v.null(),
  handler: async (ctx, { field, floor }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    const sweeps = new Sweeps(ctx);
    await sweeps.owe(field, floor);
    await sweeps.hand();
    return null;
  },
});

/**
 * One metered slice of the sweep of `fields` (`Sweeps`, {@link Settle}, {@link Swept}): the page
 * rows retired at or below the version each floor stands on, the versions and log pages below it,
 * and the fold cursors past it. It reads no head, pin or queue, so no placement or push meets it,
 * and a slice that leaves any schedules the next.
 */
export const collect = internalMutation({
  args: { fields: v.array(v.string()) },
  returns: v.null(),
  handler: async (ctx, { fields }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Sweeps(ctx).step(fields);
    return null;
  },
});

/**
 * Release every pin and snapshot hold of a replica that will never push again: one a push of
 * which was reclaimed (`EMBEDDED_REPLAY_RECLAIMED`), or one its device retired (a cleared store,
 * whose removal `rows` takes). Its device's fresh replica pins what it holds again. A slice the
 * meter allows at a time, the pins first.
 */
export const unpin = mutation({
  args: { replicaId: v.string(), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { replicaId, handles }) => {
    await Stamp.admit(ctx);
    await new Owed(ctx, handles).check();
    const writer = Writer.replica(replicaId).hex;
    const meter = new Meter(ctx);
    const more =
      (await Retention.release(ctx, writer, meter, handles)) ||
      (await Snapshots.release(ctx, writer, meter, handles));
    if (more)
      await ctx.scheduler.runAfter(0, api.sequencer.unpin, {
        replicaId,
        ...(handles === undefined ? {} : { handles }),
      });
    return null;
  },
});

/**
 * The `B` of the collaborative fields of `rows` a mutation no device ran reads: each field's head,
 * which holds every hosted write committed before it; a field with no head row yet is empty at
 * seq 0.
 */
export const hosted = query({
  args: { rows: rowsValidator },
  returns: readValidator,
  handler: async (ctx, { rows }) => {
    await new Stamp(ctx.db).ensure();
    const base = new Base(ctx.db, undefined);
    const lineages = await new Lineage(ctx.db).of(
      rows.map(({ table, rowId }) => ({ table, id: rowId })),
    );
    return await Promise.all(
      rows.map(async ({ table, rowId, fields }, at) => {
        const lineage = lineages[at] ?? rowId;
        const heads = await new Fields(ctx.db).named(table, rowId);
        return {
          table,
          rowId,
          lineage,
          fields: await Promise.all(
            fields.map(async ({ field, kind }) => {
              const ref = Lineage.ref(table, lineage, field);
              const head = heads.get(field) ?? null;
              return { field, ref, base: await new Hosted(ref, kind).read(ctx.db, base, head) };
            }),
          ),
        };
      }),
    );
  },
});

/**
 * The write of a mutation no device ran: its compile against the `B` `hosted` handed over, authored
 * by the field's hosted writer and placed at the head in this transaction.
 */
export const write = mutation({
  args: {
    writes: v.array(
      v.object({
        field: v.string(),
        kind: v.optional(v.any()),
        /** The row and name of the field, where its rendered value goes when this write starts it. */
        place: placeValidator,
        lineage: v.string(),
        /** The `B` its read handed over; absent for a field this mutation's insert starts. */
        base: v.optional(baseValidator),
        written: v.any(),
        unnamed: v.optional(v.array(unnamedValidator)),
        /** Where a searched text's copy goes, for a field this write starts. */
        search: v.optional(searchValidator),
      }),
    ),
    handles: v.optional(handlesValidator),
  },
  returns: v.null(),
  handler: async (ctx, { writes, handles }) => {
    await Stamp.admit(ctx);
    const fields = new Writes(ctx.db);
    const placed: string[] = [];
    for (const { field, kind, place, lineage, base: read, written, unnamed, search } of writes) {
      if (read === undefined) Compile.seed(kind, place, written);
      else if (read.token === "" && (await fields.row(field)) !== null)
        throw new EmbeddedInvariantError(`sequencer: an empty base for ${field}, which has a head`);
      const start =
        read === undefined || read.token === ""
          ? Writes.empty(field, kind, place, search, lineage)
          : undefined;
      const wrote = await new Hosted(field, kind).write(
        ctx,
        read ?? Base.empty(kind),
        written,
        start,
        read === undefined,
        handles,
        unnamed,
      );
      if (wrote) placed.push(field);
      else if (start !== undefined) await fields.start(field, kind, place, search, lineage);
      if (start !== undefined) await fields.ensure();
    }
    await Retention.wake(ctx, placed);
    return null;
  },
});

/**
 * Each row's lineage id, which names it inside collaborative values and names its fields
 * ({@link Lookup}).
 */
export const lineages = query({
  args: { rows: v.array(v.object({ table: v.string(), id: v.string() })) },
  returns: v.array(v.string()),
  handler: async (ctx, { rows }) => {
    await new Meter(ctx).hold({ databaseQueries: rows.length, documentsRead: rows.length });
    return await new Lineage(ctx.db).of(rows);
  },
});

/** The hosted id each lineage id names, or `null` for one no replay has inserted yet. */
export const named = query({
  args: { rows: v.array(v.object({ table: v.string(), lineage: v.string() })) },
  returns: v.array(v.union(v.string(), v.null())),
  handler: async (ctx, { rows }) => await new Lineage(ctx.db).hosted(rows),
});

// The sequencer's driver: one action places every field's queue
// in batches, started by a push's wake and stopped, resumed and relayed under a term.

/**
 * A push's wake: start the sequencer driver unless it runs with the push's search handles, as its
 * own snapshot shows them ({@link WakeLaw}); the driver reads every queue before it stops, so a
 * record queued while it ran is placed by it. A driver running with other handles, a deploy's
 * before it, may name functions the app no longer has: the wake starts the next term with its
 * own, and the older term starts no batch past its next list, its stop, resume and relay void. A
 * wake reads no queue (`Driver.wake`). See {@link DriverLaw}.
 */
export const wake = internalMutation({
  args: { handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { handles }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await Driver.wake(ctx, handles);
    return null;
  },
});

/**
 * Whether a device call with `handles` has a term to start while records are queued
 * (`Driver.due`), on the stale view the call reads it on.
 */
export const due = internalQuery({
  args: { handles: handlesValidator },
  returns: v.boolean(),
  handler: async (ctx, { handles }) => await Driver.due(ctx.db, handles),
});

/** Whether a driver runs with `handles` and its job lives, on the snapshot `snap` ({@link WakeLaw}). */
export const driving = internalQuery({
  args: { handles: v.optional(handlesValidator) },
  returns: v.object({ live: v.boolean(), snap: v.int64() }),
  handler: async (ctx, { handles }) => ({
    live: await Driver.live(ctx.db, handles),
    snap: ctx.meta.getSnapshotTs(),
  }),
});

/** A device call's handles start a term when `wake`, and run what refused ones left (`Driver.revive`). */
export const revive = internalMutation({
  args: { handles: v.optional(handlesValidator), wake: v.boolean() },
  returns: v.null(),
  handler: async (ctx, { handles, wake }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await Driver.revive(ctx, handles, wake);
    return null;
  },
});

export const drive = internalAction({
  args: { term: v.number(), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { term, handles }) => {
    await new Driver(ctx, term, handles).run();
    return null;
  },
});

/** Hand the driver's term to a fresh `drive`, recording its job so a wake can tell it lives. */
export const relay = internalMutation({
  args: { term: v.number(), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { term, handles }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term) return null;
    const job = await ctx.scheduler.runAfter(0, internal.sequencer.drive, {
      term,
      ...(handles === undefined ? {} : { handles }),
    });
    await ctx.db.patch(driver._id, { job });
    return null;
  },
});

/**
 * Every field's oldest `limit` queued records, in arrival order, but those of the batches `after`
 * (placed, or being placed as this reads), and the driver's current term: the next batch of each,
 * for a driver of that term. A `resting` record (one whose batch of one lost to contention, or
 * whose refusal failed) holds its field: nothing at or after it is listed, so no later record of
 * the field is placed ahead of it. The `by_field` index is skipped from field to field, each
 * queue document read once, so a listing reads the ids it hands out and those of `after` it
 * passes, never a hot field's backlog.
 */
export const queued = internalQuery({
  args: { limit: v.number(), after: v.array(v.id("queue")), resting: v.array(v.id("queue")) },
  returns: v.object({
    term: v.number(),
    listing: v.array(v.object({ field: v.string(), ids: v.array(v.id("queue")) })),
  }),
  handler: async (ctx, { limit, after, resting }) => {
    const placing = new Set<string>(after);
    const held = new Set<string>(resting);
    const listing: Listing = [];
    let head = await ctx.db.query("queue").withIndex("by_field").first();
    while (head !== null) {
      const { field, _id: first, _creationTime: since } = head;
      const ids: Id<"queue">[] = [];
      const holds = held.has(first);
      if (!holds && !placing.has(first)) ids.push(first);
      if (!holds && ids.length < limit) {
        const rest = ctx.db
          .query("queue")
          .withIndex("by_field", (q) => q.eq("field", field).gt("_creationTime", since));
        for await (const entry of rest) {
          if (held.has(entry._id)) break;
          if (placing.has(entry._id)) continue;
          ids.push(entry._id);
          if (ids.length >= limit) break;
        }
      }
      if (ids.length > 0) listing.push({ field, ids });
      head = await ctx.db
        .query("queue")
        .withIndex("by_field", (q) => q.gt("field", field))
        .first();
    }
    const driver = await ctx.db.query("sequencers").first();
    return { term: driver?.term ?? 0, listing };
  },
});

/** Mark the driver of `term` stopped, so the next push's wake starts another. */
export const stop = internalMutation({
  args: { term: v.number() },
  returns: v.null(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver !== null && driver.term === term) await ctx.db.patch(driver._id, { running: false });
    return null;
  },
});

/**
 * Mark the stopped driver of `term` running again, for records queued before its stop; answers
 * false when a wake has started another term meanwhile, which places them instead.
 */
export const resume = internalMutation({
  args: { term: v.number() },
  returns: v.boolean(),
  handler: async (ctx, { term }) => {
    const driver = await ctx.db.query("sequencers").first();
    if (driver === null || driver.term !== term || driver.running) return false;
    await ctx.db.patch(driver._id, { running: true });
    return true;
  },
});

/** One batch of a field's sequencer chain, for its `drive` action. */
export const sequence = internalMutation({
  args: { field: v.string(), ids: v.array(v.id("queue")), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { field, ids, handles }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Batch(ctx, handles).place(field, ids);
    await new Detached(ctx, handles).wake(field);
    return null;
  },
});

/**
 * Refuse the queued record `id`, which failed placing alone (`Driver`), with the `ConvexError`
 * `data` it threw: placed as a Head of its Head writer that writes nothing ({@link Reject}), which
 * its device archives as a `rejected` revision naming the failure, so the field's chain goes on
 * past it.
 */
export const reject = internalMutation({
  args: {
    field: v.string(),
    id: v.id("queue"),
    data: v.optional(v.any()),
    handles: v.optional(handlesValidator),
  },
  returns: v.null(),
  handler: async (ctx, { field, id, data, handles }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Batch(ctx, handles).refuse(field, id, data);
    await new Detached(ctx, handles).wake(field);
    return null;
  },
});

/**
 * A sequenced field's disclosure and feed ({@link Capability}, {@link Feed}): what a page
 * answer mints for a field it read, and the canonical entries a device follows from there, each
 * answer minting the capability of the seq it reaches.
 */

/**
 * The capability of a field its caller's page discloses: the head's seq and `cap(I, F, seq)`.
 * The application calls it only from a page whose run read the field.
 */
export const disclose = query({
  args: { field: v.string(), identity: v.optional(v.string()) },
  returns: capabilityValidator,
  handler: async (ctx, { field, identity }) => {
    await new Stamp(ctx.db).ensure();
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a disclosure of no field");
    return { seq: doc.seq, cap: (await Capabilities.open(ctx.db)).cap(identity, field, doc.seq) };
  },
});

/**
 * The collaborative fields of `rows` as a hosted read renders them: each row's lineage, and each
 * field's `fieldRef` with, for each field `built` names, its head's seq, its value and the
 * capability for `identity` a page that reads it discloses ({@link Disclose}), `returned` without
 * its value ({@link Returned}). A field it does not build answers its seq only while it stands
 * at 0, its kind's empty value, which discloses nothing the schema does not; once it has started it answers its `fieldRef` alone, a manifest. A
 * required field with no head yet stands at seq 0, and has a capability once the deployment holds a
 * secret, which the first field to start makes; an optional one no write has started is absent, and
 * left out ({@link Absent}). Each row reads all its heads in one index range ({@link Ranged}),
 * so a page reruns when any field of a row it read moves ({@link Rerun}), a row an earlier render
 * ranged only the heads of its `fields` ({@link Twice}), and for a page read's
 * replica (`carry`) each built field's open ({@link Carried}). It
 * renders the rows in waves ({@link Grown}), a wave's rows and a row's fields together, and
 * answers the prefix it took: past the first, it stops once the transaction cannot hold back its
 * costliest row so far (`short`, Convex's text for the limit that row would cross), or before the row
 * that would carry its result past Convex's limit on a function's result ({@link Whole}), where
 * its caller asks again from there.
 */
export const render = query({
  args: {
    rows: renderedRowsValidator,
    built: v.array(v.string()),
    outlined: v.optional(v.array(v.string())),
    returned: v.optional(v.array(v.string())),
    identity: v.optional(v.string()),
    carry: v.optional(v.object({ writer: v.bytes(), ids: idFieldsValidator })),
  },
  returns: v.object({
    rows: v.array(
      v.object({
        lineage: v.string(),
        fields: v.array(
          v.object({
            field: v.string(),
            ref: v.string(),
            seq: v.optional(v.number()),
            cap: v.optional(v.string()),
            value: v.optional(v.any()),
            /** {@link Carried} */
            opened: v.optional(v.bytes()),
            lazy: v.optional(v.array(v.object({ at: v.string(), list: v.boolean() }))),
          }),
        ),
      }),
    ),
    short: v.optional(v.string()),
    used: v.record(v.string(), v.number()),
  }),
  handler: async (ctx, { rows, built, outlined, returned, identity, carry }) => {
    const meter = new Meter(ctx);
    const [, secret, first] = await Promise.all([
      new Stamp(ctx.db).ensure(),
      Secret.find(ctx.db),
      meter.metrics(),
    ]);
    const rendered = new Rendered(ctx.db);
    const heads = new Fields(ctx.db);
    const lineages = new Lineage(ctx.db);
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const builds = new Set(built);
    const outlines = new Set(outlined);
    const shows = new Set([...built, ...(returned ?? [])]);
    const opener =
      carry === undefined || capabilities === undefined
        ? undefined
        : { hex: new Writer(Bytes.of(carry.writer)).hex, ids: carry.ids };
    const shownRow = async ({ table, rowId, fields, lineage: ranged }: (typeof rows)[number]) => {
      const found =
        ranged === undefined
          ? await heads.named(table, rowId)
          : await heads.each(
              table,
              rowId,
              fields.map(({ field }) => field),
            );
      const lineage =
        ranged ??
        (found.size === 0
          ? ((await lineages.of([{ table, id: rowId }]))[0] ?? rowId)
          : ([...found.values()][0]?.lineage ?? rowId));
      const shown = (
        await Promise.all(
          fields.map(async ({ field, kind, optional }) => {
            const head = found.get(field);
            const started = head !== undefined && head.seq > 0;
            if (!shows.has(field) && started) return { entry: { field, ref: head.field } };
            const store =
              head === undefined
                ? undefined
                : new Store(ctx.db, head.field, "", head.seq, undefined, Store.carried(head));
            const text = Texts.of(kind) !== undefined;
            const read:
              | { ref: string; seq: number; value?: Shown["value"]; lazy?: readonly Lazy[] }
              | undefined =
              head === undefined ||
              store === undefined ||
              (text ? head.roots === undefined : head.rendered === undefined)
                ? undefined
                : !builds.has(field)
                  ? { ref: head.field, seq: head.seq }
                  : text
                    ? await Texts.shown(ctx.db, head, store)
                    : outlines.has(field)
                      ? await rendered.outline(head, kind)
                      : await rendered.shown(head);
            if (
              optional === true &&
              !started &&
              (shows.has(field) ? read === undefined : head === undefined)
            )
              return undefined;
            const ref = read?.ref ?? Lineage.ref(table, lineage, field);
            const seq = read?.seq ?? 0;
            return {
              entry: {
                field,
                ref,
                seq,
                ...(capabilities === undefined
                  ? {}
                  : { cap: capabilities.cap(identity, ref, seq) }),
                ...(read?.value === undefined || !builds.has(field) ? {} : { value: read.value }),
                ...(read?.lazy === undefined ? {} : { lazy: [...read.lazy] }),
              },
              carry:
                read === undefined || seq === 0 || head === undefined
                  ? undefined
                  : { read: read.lazy === undefined ? read : { ref, seq }, head, store },
            };
          }),
        )
      ).filter((field) => field !== undefined);
      return { lineage, shown };
    };
    const answered = [];
    let most: Partial<Usage> = {};
    let widest = 0;
    let metrics = first;
    const empty = DocumentSize.value({ rows: [], used: Meter.usage(metrics) });
    let bytes = empty;
    let at = 0;
    while (at < rows.length) {
      const before = Meter.usage(metrics);
      const room = Math.max(
        1,
        Math.floor((LIMITS.functionResultBytes - bytes) / Math.max(1, widest)),
      );
      const wave = rows.slice(at, at + Math.max(1, Math.min(at, Meter.many(metrics, most), room)));
      at += wave.length;
      const read = await Promise.all(wave.map(shownRow));
      const carrying = read.map(
        ({ shown }) =>
          shown.filter((field) => "carry" in field && field.carry !== undefined).length,
      );
      const opened: (ArrayBuffer | undefined)[][] = read.map(() => []);
      let next = opener === undefined ? read.length : 0;
      while (next < read.length) {
        if (carrying[next] === 0) {
          next += 1;
          continue;
        }
        const mid = await meter.metrics();
        const spent = Meter.most(most, before, Meter.usage(mid));
        let reserved = 0;
        let end = next;
        while (end < read.length) {
          reserved += carrying[end] ?? 0;
          const reserve = Meter.plus(Meter.STEP, Meter.times(PAGE, reserved));
          if (Meter.short(mid, Meter.plus(spent, reserve)) !== undefined) break;
          end += 1;
        }
        if (end === next) break;
        const taken = await Promise.all(
          read
            .slice(next, end)
            .map(({ shown }) =>
              Promise.all(
                shown.map(async (field) =>
                  opener === undefined ||
                  !("carry" in field) ||
                  field.carry === undefined ||
                  field.entry.cap === undefined
                    ? undefined
                    : await carried(
                        ctx,
                        opener,
                        field.carry.head,
                        field.carry.store,
                        field.carry.read,
                      ),
                ),
              ),
            ),
        );
        for (const [row, open] of taken.entries()) opened[next + row] = open;
        next = end;
      }
      metrics = await meter.metrics();
      most = Meter.most(most, before, Meter.usage(metrics));
      const short = at < rows.length ? Meter.short(metrics, most) : undefined;
      const tail =
        short === undefined
          ? 0
          : DocumentSize.value({ rows: [], short, used: Meter.usage(metrics) }) - empty;
      for (const [row, { lineage, shown }] of read.entries()) {
        const bare = { lineage, fields: shown.map(({ entry }) => entry) };
        const full = {
          lineage,
          fields: shown.map(({ entry }, field) => {
            const open = opened[row]?.[field];
            return open === undefined ? entry : { ...entry, opened: open };
          }),
        };
        const last = row === read.length - 1 ? tail : 0;
        let answer = opened[row]?.some((open) => open !== undefined) === true ? full : bare;
        let size = DocumentSize.value(answer);
        if (answer !== bare && bytes + size + last > LIMITS.functionResultBytes) {
          answer = bare;
          size = DocumentSize.value(answer);
        }
        if (answered.length > 0 && bytes + size + last > LIMITS.functionResultBytes)
          return { rows: answered, used: Meter.usage(metrics) };
        bytes += size;
        widest = Math.max(widest, size);
        answered.push(answer);
      }
      if (short !== undefined) return { rows: answered, short, used: Meter.usage(metrics) };
    }
    return { rows: answered, used: Meter.usage(metrics) };
  },
});

/** {@link Carried}: `opt(mark) root tops count(pages) page* count(named) (table id lineage)*`. */
async function carried(
  ctx: QueryCtx,
  opener: { hex: string; ids: IdFields },
  doc: Doc<"heads">,
  store: Store | undefined,
  shown: { ref: string; seq: number; value?: Shown["value"] },
): Promise<ArrayBuffer | undefined> {
  const { hex, ids } = opener;
  const page = await snapshotPage(ctx.db, Snapshots.version(doc, hex), new Uint8Array(), store);
  if (!page.done) return undefined;
  const { value } = shown;
  const { root, tops } = rooted(doc);
  const named = await shownNamed(
    ctx.db,
    doc,
    ids,
    value === undefined ? undefined : { ...shown, value },
  );
  return Bytes.buffer(
    Codec.encode((out) => {
      out.bool(doc.mark !== undefined);
      if (doc.mark !== undefined) out.bytes(Bytes.of(doc.mark));
      out.bytes(root);
      out.bytes(tops);
      out.count(page.pages.length);
      for (const bytes of page.pages) out.bytes(Bytes.of(bytes));
      out.count(named.length);
      for (const pair of named) {
        out.str(pair.table);
        out.str(pair.id);
        out.str(pair.lineage);
      }
    }, 256),
  );
}

const tailValidator = v.object({
  entries: v.array(v.bytes()),
  heads: v.array(v.object({ seq: v.number(), own: v.bytes() })),
  seq: v.number(),
  mark: v.optional(v.bytes()),
  capability: capabilityValidator,
  kept: v.number(),
  named: v.array(namedValidator),
});

/**
 * Each field's canonical entries past its `after`: one answer page of each, read under the
 * capability of a seq at or past the log's floor, answering the capability of the newest seq it or
 * that capability reaches, which the device keeps for its next read ({@link Feed}). Beside them,
 * each Head entry's record as the deployment wrote it, by seq, which its writer's branch replays as
 * its own ({@link HeadLaw}), as the writer's later records fold it in their `B`, and `kept`, the
 * oldest seq the field keeps but for pins and queued records: a device whose pin stands below it
 * raises its pin, so a pin holds the floor at most one base behind where the field would keep it.
 * A field with nothing new answers `null` ({@link Quiet}), and one whose state moved back under the
 * device `diverged` ({@link Marked}).
 */
export const feed = query({
  args: {
    identity: v.optional(v.string()),
    fields: v.array(
      v.object({
        field: v.string(),
        after: v.number(),
        mark: v.optional(v.bytes()),
        seq: v.number(),
        cap: v.optional(v.string()),
      }),
    ),
    ids: idFieldsValidator,
  },
  returns: v.array(
    v.union(v.null(), v.literal("diverged"), tailValidator, Fieldwise.refusedValidator),
  ),
  handler: async (ctx, { identity, fields, ids }) => {
    await new Stamp(ctx.db).ensure();
    const capabilities = await Capabilities.open(ctx.db);
    const lineage = new Lineage(ctx.db);
    return await Fieldwise.each(ctx, fields, async ({ field, after, mark, seq, cap }) => {
      capabilities.check(identity, field, seq, cap);
      const doc = await new Fields(ctx.db).row(field);
      if (doc !== null && doc.seq < after) return "diverged";
      const {
        rows,
        named,
        at,
        mark: reaches,
      } = doc !== null && doc.seq <= after
        ? { rows: [], named: [], at: doc.mark, mark: doc.mark }
        : await new Log(ctx.db, field).after(
            after,
            LIMITS.arrayItems,
            new Meter(ctx),
            async (page) =>
              page.length > 0 && Lineage.typed(ids, doc)
                ? Lineage.named(
                    ids,
                    doc,
                    await lineage.pairs(
                      page.flatMap((row) => Lineage.introduced(Bytes.of(row.entry))),
                    ),
                  )
                : [],
          );
      if (
        mark !== undefined &&
        (doc?.seq === after || at !== undefined) &&
        (at === undefined || !Bytes.equal(Bytes.of(mark), Bytes.of(at)))
      )
        return "diverged";
      const reached = rows.at(-1)?.seq ?? after;
      const newest = Math.max(reached, seq);
      const floors = new Floors(ctx.db);
      if (rows.length === 0 && newest <= after && !(await floors.above(field, seq))) {
        if (doc === null) throw Capabilities.gone(field, seq);
        return null;
      }
      capabilities.check(identity, field, seq, cap, await floors.past(field, seq));
      return {
        entries: rows.map((row) => row.entry),
        heads: rows.flatMap((row) => {
          if (row.head === undefined) return [];
          if (row.own !== undefined) return [{ seq: row.seq, own: row.own }];
          if (row.changes === undefined) return [];
          // A text Head's record form: its resolved edits, which its writer places as its own.
          const own = encodeHead({
            base: row.base,
            clock: 0,
            edits: [],
            fixes: Owns.fixes([]),
            resolved: Rows.changes(row),
          });
          return [{ seq: row.seq, own: Bytes.buffer(own) }];
        }),
        seq: reached,
        ...(reaches === undefined ? {} : { mark: reaches }),
        capability: { seq: newest, cap: capabilities.cap(identity, field, newest) },
        kept: doc === null ? 0 : await Retention.kept(ctx.db, doc),
        named,
      };
    });
  },
});

/** {@link Receipt} */
export const placed = query({
  args: { replicaId: v.string(), field: v.string(), counter: v.number() },
  returns: v.union(v.null(), v.object({ heads: v.array(v.bytes()) }), v.literal("swept")),
  handler: async (ctx, { replicaId, field, counter }) => {
    const hex = Writer.replica(replicaId).hex;
    const exact = (table: "placements" | "queue") =>
      ctx.db
        .query(table)
        .withIndex("by_field_and_hex_and_counter", (q) =>
          q.eq("field", field).eq("hex", hex).eq("counter", counter),
        )
        .first();
    if ((await exact("queue")) !== null) return null;
    const heads = await ctx.db
      .query("replaced")
      .withIndex("by_field_and_hex_and_counter", (q) =>
        q.eq("field", field).eq("hex", hex).lte("counter", counter),
      )
      .collect();
    if (heads.length > 0) return { heads: heads.map(({ entry }) => entry) };
    return (await exact("placements")) === null ? "swept" : { heads: [] };
  },
});

/**
 * A sequenced field's snapshot ({@link Install}): `open` pins the head under a hold, `read` pages
 * its visible tree, `close` releases it, each under the capability of the field's caller.
 */

/**
 * One answer page of the snapshot `hold` holds from `after`, and where to go on: the pinned
 * version's pages in depth-first order, a text's trees' or any other kind's directory and the
 * trees it names, at most `snapshotPages` of them and stopping past `snapshotBytes`.
 */
async function snapshotPage(
  db: QueryCtx["db"],
  hold: Version,
  after: Uint8Array,
  store?: Store,
): Promise<{ pages: ArrayBuffer[]; next: ArrayBuffer; done: boolean }> {
  let page: { pages: Uint8Array[]; next: Uint8Array; done: boolean };
  if (hold.tops !== undefined)
    page = await Kinds.snapshot(
      db,
      hold.field,
      { seq: hold.seq, tops: Bytes.of(hold.tops) },
      hold.writer,
      after,
      store,
    );
  else {
    if (hold.roots === undefined)
      throw new EmbeddedInvariantError("sequencer: a snapshot with no tops");
    const roots = decodeRoots(Bytes.of(hold.roots));
    page = await Texts.snapshot(
      db,
      hold.field,
      hold.seq,
      Store.tops(roots).map((key) => ({ key, aliases: roots.aliases })),
      hold.writer,
      after,
      Texts.below,
      store,
    );
  }
  return {
    pages: page.pages.map((bytes) => Bytes.buffer(bytes)),
    next: Bytes.buffer(page.next),
    done: page.done,
  };
}

/**
 * The pairs the field's value at its head names: the snapshot an open pins is that value. A field
 * that writes a rope (every kind but a text) has one at its head's seq; its value is read only for
 * a field whose validator types `v.id`, since no other names a pair.
 */
async function shownNamed(
  db: QueryCtx["db"],
  doc: Doc<"heads">,
  ids: IdFields,
  rendered: Shown | undefined,
) {
  const { table, rowId, name } = doc;
  if (doc.roots !== undefined || table === undefined || rowId === undefined || name === undefined)
    return [];
  if (!Lineage.typed(ids, doc)) return [];
  const shown = rendered ?? (await new Rendered(db).shown(doc));
  if (shown === undefined)
    throw new EmbeddedInvariantError(
      `sequencer: ${doc.field} at seq ${doc.seq} has no rendered value`,
    );
  return Lineage.named(ids, doc, await new Lineage(db).pairs([shown.value]));
}

async function opening(
  db: QueryCtx["db"],
  doc: Doc<"heads">,
  page: Infer<typeof snapshotPageValidator>,
  held: Infer<typeof runValidator>[],
  capability: Infer<typeof capabilityValidator>,
  ids: IdFields,
  rendered?: Shown,
): Promise<Infer<typeof shownValidator>> {
  const { root, tops } = rooted(doc);
  return {
    seq: doc.seq,
    ...(doc.mark === undefined ? {} : { mark: doc.mark }),
    root: Bytes.buffer(root),
    tops: Bytes.buffer(tops),
    held,
    capability,
    page,
    named: await shownNamed(db, doc, ids, rendered),
  };
}

function rooted(doc: Doc<"heads">): { root: Uint8Array; tops: Uint8Array } {
  if (doc.roots === undefined) return { root: Kinds.root(doc), tops: Kinds.head(doc).tops };
  const tops = Bytes.of(doc.roots);
  return { root: Texts.root(decodeRoots(tops), Texts.of(doc.kind) === "rich"), tops };
}

const openedValidator = v.object({ hold: v.optional(v.string()), ...shownValidator.fields });

const openingValidator = v.array(
  v.union(
    v.object({ answer: shownValidator, version: v.object(versionFields) }),
    Fieldwise.refusedValidator,
  ),
);

const openReturns = v.array(v.union(openedValidator, Fieldwise.refusedValidator));

const openArgs = {
  writer: v.bytes(),
  identity: v.optional(v.string()),
  fields: v.array(
    v.object({
      field: v.string(),
      pending: v.array(runValidator),
      seq: v.number(),
      cap: v.optional(v.string()),
    }),
  ),
  ids: idFieldsValidator,
};

/** What `open` answers of each field and the version it would hold, on the push's snapshot. */
export const opened = internalQuery({
  args: openArgs,
  returns: openingValidator,
  handler: async (ctx, { writer, identity, fields, ids }) => {
    const capabilities = await Capabilities.open(ctx.db);
    const hex = new Writer(Bytes.of(writer)).hex;
    return await Fieldwise.each(ctx, fields, async ({ field, pending, seq, cap }) => {
      const doc = await new Fields(ctx.db).row(field);
      // An open serves the head, not the log below it, so a capability of this caller and field
      // discloses it at any seq: only a feed read past the floor is stale.
      capabilities.check(identity, field, seq, cap);
      if (doc === null) throw Capabilities.gone(field, seq);
      const version = Snapshots.version(doc, hex);
      const page = await snapshotPage(
        ctx.db,
        version,
        new Uint8Array(),
        new Store(ctx.db, field, "", doc.seq, undefined, Store.carried(doc)),
      );
      // A record that has left the queue, merged or Head'ed, was placed by a batch this
      // snapshot reads past, so it holds its entry; every other one the device holds pending is
      // authored again on it. The device's pushes commit in order before this, so its replica's
      // admission row answers for each of `pending` it pushed.
      const held = await Held.of(ctx.db, field, hex, pending);
      const capability = { seq: doc.seq, cap: capabilities.cap(identity, field, doc.seq) };
      return { answer: await opening(ctx.db, doc, page, held, capability, ids), version };
    });
  },
});

/**
 * Open a snapshot of the head as the push's snapshot holds it (`opened`) and, while pages are left
 * to read, hold that version under the opening replica's hold of the field, so collection keeps
 * its pages and the log from its seq until the device closes it or opens the field again; the hold
 * reads the version again here, which only a floor moving past it deletes. Either way it ends any
 * hold its earlier open left. Its caller shows a capability of the field, at any seq, since the
 * open serves the head and not the log; it answers the hold, if one was taken, its seq, its root,
 * the version's tops (a text's `Roots`, empty for any other kind), its capability, and which of
 * the opener's `pending` records it holds ({@link InstallLaw}).
 */
export const open = mutation({
  args: { ...openArgs, handles: v.optional(handlesValidator) },
  returns: openReturns,
  handler: async (ctx, { handles, ...args }): Promise<Infer<typeof openReturns>> => {
    await Stamp.admit(ctx);
    await new Owed(ctx, handles).check();
    const read: Infer<typeof openingValidator> = await ctx.runQuery(
      internal.sequencer.opened,
      args,
      { useStaleSnapshot: true },
    );
    const detached = new Detached(ctx, handles);
    const woken: string[] = [];
    const opened: Infer<typeof openReturns> = [];
    for (const each of read) {
      if ("refused" in each) {
        opened.push(each);
        continue;
      }
      const { answer, version } = each;
      const more = !answer.page.done;
      if (more) await Tops.stood(ctx.db, [{ field: version.field, needs: version.seq }]);
      const { hold, released } = await Snapshots.open(ctx.db, version, more);
      if (released) {
        await detached.wake(version.field);
        woken.push(version.field);
      }
      opened.push(hold === undefined ? answer : { ...answer, hold });
    }
    await Retention.wake(ctx, woken);
    return opened;
  },
});

/** A first answer page's most: `snapshotPages` ranges, and `snapshotBytes` past one page. */
const PAGE: Partial<Usage> = {
  databaseQueries: LIMITS.snapshotPages,
  documentsRead: LIMITS.snapshotPages,
  bytesRead: LIMITS.snapshotBytes + LIMITS.documentBytes,
};

/**
 * One answer page of a held snapshot from `after`, and where to go on: the pinned version's pages
 * in depth-first order, a text's trees' or any other kind's directory and the trees it names, at
 * most `snapshotPages` of them and stopping past `snapshotBytes`. A device stages a bounded answer
 * whatever the field's size, and the hold names everything a read needs: no read meets a batch.
 */
export const read = query({
  args: {
    identity: v.optional(v.string()),
    reads: v.array(v.object({ hold: v.string(), cap: v.optional(v.string()), after: v.bytes() })),
  },
  returns: v.array(v.union(snapshotPageValidator, Fieldwise.refusedValidator)),
  handler: async (ctx, { identity, reads }) => {
    await new Stamp(ctx.db).ensure();
    const snapshots = new Snapshots(ctx.db);
    return await Fieldwise.each(ctx, reads, async (args) => {
      const hold = await snapshots.held({ ...args, identity });
      if (hold === null)
        throw new EmbeddedInvariantError("sequencer: a snapshot read after its close");
      return await snapshotPage(ctx.db, hold, Bytes.of(args.after));
    });
  },
});

/** Close each snapshot: its pages are no longer pinned, and collection drains what it held back. */
export const close = mutation({
  args: {
    identity: v.optional(v.string()),
    holds: v.array(v.object({ hold: v.string(), cap: v.optional(v.string()) })),
    handles: v.optional(handlesValidator),
  },
  returns: v.array(v.union(v.null(), Fieldwise.refusedValidator)),
  handler: async (ctx, { identity, holds, handles }) => {
    await Stamp.admit(ctx);
    await new Owed(ctx, handles).check();
    const snapshots = new Snapshots(ctx.db);
    const detached = new Detached(ctx, handles);
    const released: string[] = [];
    const closed = await Fieldwise.each(ctx, holds, async (args) => {
      const hold = await snapshots.held({ ...args, identity });
      if (hold === null) return null;
      await ctx.db.delete(hold._id);
      await detached.wake(hold.field);
      released.push(hold.field);
      return null;
    });
    await Retention.wake(ctx, released);
    return closed;
  },
});

/**
 * Detach the collaborative fields of `rows`, which the calling mutation deleted: each field's
 * documents are collected by its own pass (`Detached`) once nothing needs them.
 */
export const detach = mutation({
  args: { rows: deletedValidator, handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { rows, handles }) => {
    await Stamp.admit(ctx);
    await new Detached(ctx, handles).rows(rows);
    return null;
  },
});

/** The row of each of `fields` whose head stands undetached, which a refused push looks for. */
export const attached = query({
  args: { fields: v.array(v.string()) },
  returns: v.array(v.object({ table: v.string(), rowId: v.string() })),
  handler: async (ctx, { fields }) => await Detached.attached(ctx.db, fields),
});

/**
 * A version of the searched texts `fields` of each of `rows`, whose search filters the calling
 * mutation changed ({@link Filter}): each text as its head renders it, read in the
 * caller's transaction, so the write meets the field's batch on the head.
 */
export const version = mutation({
  args: {
    rows: v.array(v.object({ table: v.string(), rowId: v.string(), fields: v.array(v.string()) })),
    handles: v.optional(handlesValidator),
  },
  returns: v.null(),
  handler: async (ctx, { rows, handles }) => {
    await Stamp.admit(ctx);
    const base = new Base(ctx.db, undefined);
    const search = new Search(ctx, handles);
    for (const { table, rowId, fields } of rows) {
      const heads = await new Fields(ctx.db).named(table, rowId);
      for (const field of fields) {
        const head = heads.get(field);
        if (head?.search === undefined) continue;
        const read = await new Hosted(head.field, head.kind).read(ctx.db, base, head);
        if (read.text === undefined)
          throw new EmbeddedInvariantError(`sequencer: searched field ${field} renders no text`);
        await search.write(head, read.text);
      }
    }
    return null;
  },
});

/**
 * A filter write's or a delete's settlement of a searched text's versions, run once (`Search`),
 * which wakes the pass of a deleted row's field waiting for it.
 */
export const retire = internalMutation({
  args: { duty: v.id("searchDuties"), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { duty, handles }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    let detached: string | undefined;
    try {
      detached = await new Search(ctx, handles).retire(duty);
    } catch (error) {
      if (!Search.moved(error)) throw error;
      await Owed.add(ctx.db, { duty });
      return null;
    }
    if (detached !== undefined) await new Detached(ctx, handles).wake(detached);
    return null;
  },
});

/** What a settlement deletes, on the stale view its caller asks for (`Search.settlement`). */
export const settlement = internalQuery({
  args: { field: v.string(), ts: v.int64() },
  returns: settlementValidator,
  handler: async (ctx, args) => await Search.settlement(ctx.db, ctx.meta.getSnapshotTs(), args),
});

/**
 * Which of `hits`, versions a search over a searched text's versions ranked, count (rule R,
 * `Search.selected`), each by its row and its version's commit timestamp, and the snapshot that
 * answered: a mutation's search reads it on a stale view.
 */
export const selected = query({
  args: {
    hits: v.array(
      v.object({ table: v.string(), rowId: v.string(), field: v.string(), ts: v.int64() }),
    ),
  },
  returns: v.object({ snap: v.int64(), selected: v.array(v.boolean()) }),
  handler: async (ctx, { hits }) => {
    const lineages = await new Lineage(ctx.db).of(
      hits.map(({ table, rowId }) => ({ table, id: rowId })),
    );
    const selected = [];
    for (const [at, { table, rowId, field, ts }] of hits.entries())
      selected.push(
        await Search.selected(ctx.db, Lineage.ref(table, lineages[at] ?? rowId, field), ts),
      );
    return { snap: ctx.meta.getSnapshotTs(), selected };
  },
});

/** The settlements of `field` whose jobs ended without running them, on a stale view. */
export const ended = internalQuery({
  args: { field: v.string() },
  returns: v.object({ snap: v.int64(), duties: v.array(v.id("searchDuties")) }),
  handler: async (ctx, { field }) => ({
    snap: ctx.meta.getSnapshotTs(),
    duties: await Search.ended(ctx.db, field),
  }),
});

/**
 * The versions the marks of searched text `field` of row `rowId` of `table` name, and the
 * settlements it still owes: none once it rests.
 */
export const searched = query({
  args: { table: v.string(), rowId: v.string(), field: v.string() },
  returns: v.object({ versions: v.array(v.string()), duties: v.number() }),
  handler: async (ctx, { table, rowId, field }) => {
    const [lineage] = await new Lineage(ctx.db).of([{ table, id: rowId }]);
    const ref = Lineage.ref(table, lineage ?? rowId, field);
    const marks = await ctx.db
      .query("searchMarks")
      .withIndex("by_field_and_ts", (q) => q.eq("field", ref))
      .collect();
    const duties = await ctx.db
      .query("searchDuties")
      .withIndex("by_field_and_ts", (q) => q.eq("field", ref))
      .collect();
    return { versions: marks.map(({ version }) => version), duties: duties.length };
  },
});

/** One slice of a detached field's collection (`Detached`). */
export const reap = internalMutation({
  args: { field: v.string(), handles: v.optional(handlesValidator) },
  returns: v.null(),
  handler: async (ctx, { field, handles }) => {
    if ((await new Stamp(ctx.db).read()) !== "current") return null;
    await new Detached(ctx, handles).step(field);
    return null;
  },
});

/** The tables still holding a document of `field`: none once a detached field is collected. */
export const kept = query({
  args: { field: v.string() },
  returns: v.array(v.string()),
  handler: async (ctx, { field }) => await Detached.kept(ctx.db, field),
});

/**
 * The field's counts: its pages live, written and reused, its text copy's shape, its floor, the
 * lowest pin any replica holds of it and the lowest placement kept.
 */
export const stats = query({
  args: { field: v.string() },
  returns: v.union(
    v.null(),
    v.object({
      seq: v.number(),
      count: v.number(),
      level: v.union(v.null(), v.number()),
      floor: v.number(),
      pin: v.union(v.null(), v.number()),
      placed: v.union(v.null(), v.number()),
      dropped: v.number(),
      root: v.bytes(),
    }),
  ),
  handler: async (ctx, { field }) => {
    const doc = await new Fields(ctx.db).row(field);
    if (doc === null) return null;
    const roots = doc.roots === undefined ? undefined : decodeRoots(Bytes.of(doc.roots));
    const view = roots?.view?.node;
    return {
      seq: doc.seq,
      count: roots === undefined ? doc.count : (roots.view?.weight ?? 0),
      level: view === undefined ? null : view.kind === "page" ? view.key.position.level : 0,
      floor: await new Floors(ctx.db).of(field),
      pin:
        (
          await ctx.db
            .query("pins")
            .withIndex("by_field_and_seq", (q) => q.eq("field", field))
            .first()
        )?.seq ?? null,
      placed:
        (
          await ctx.db
            .query("placements")
            .withIndex("by_field_and_seq", (q) => q.eq("field", field))
            .first()
        )?.seq ?? null,
      dropped: doc.dropped,
      root: Bytes.buffer(
        roots === undefined ? Kinds.root(doc) : Texts.root(roots, Texts.of(doc.kind) === "rich"),
      ),
    };
  },
});

// Convex keeps this module's evaluated context for the next call it serves; the module keeps no
// state.
export const experimental_reuseContext = true;
