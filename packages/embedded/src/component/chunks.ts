import { ConvexError, type Infer, v } from "convex/values";

import { EmbeddedInvariantError, hostedError } from "../lib/error";
import { Reserved } from "./reserved";
import type { Usage } from "../lib/limit";
import { internalQuery, mutation, type MutationCtx, query, type QueryCtx } from "./server";
import { Answers, type Chunks } from "./chunked/answer";
import { keptValidator } from "./chunked/applied";
import { Check } from "./chunked/check";
import { FurtherReads } from "./chunked/further";
import { type Answer, Folder } from "./chunked/fold";
import { Host } from "./chunked/hosted";
import { Log } from "./chunked/log";
import { type Snap, snapValidator } from "./chunked/snapshot";
import { ConvexReads } from "./chunked/reads";
import { ConvexStore, stored } from "./chunked/store";
import { Draft } from "./chunked/draft";
import { Frames } from "./frames";
import { ensureKind, kindValidator } from "./chunked/kind";
import { Folds } from "./chunked/folds";
import { framedValidator, Patched } from "./chunked/patched";
import { pairValidator, sameVersion, versionValidator } from "./chunked/version";
import { bareValidator, judgedValidator } from "./sequenced/answers";
import { Paged, pagedValidator } from "../server/paged";
import {
  followedValidator,
  refusedFollowValidator,
  renewedFollowValidator,
  startedValidator,
} from "../server/batch";
import {
  askedValidator,
  type Folded as HeldFolds,
  type Held,
  heldFieldValidator,
  heldValidator,
  Holder,
} from "./chunked/holder";
import { Ancestry } from "./sequenced/ancestry";
import { Capabilities } from "./sequenced/capabilities";
import { Admissions } from "./sequenced/admissions";
import { Meter, readValidator } from "./meter";
import { handlesValidator } from "./handles";
import { Reset } from "./reset";
import { Stamp, stoodValidator } from "./stamp";
import { Contract } from "./contract";
import { Controls } from "./sequenced/controls";
import { logPast, ORIGIN, pastOrder } from "./sequenced/log";
import { ROWS } from "./chunked/fold";
import { markersValidator, nextValidator, statusAnswerValidator } from "./status";
import type {
  Follow,
  Hold,
  Hosted as HostedLaw,
  Owed,
  Settled,
  Slice,
  Snapshot,
  Wedged,
} from "../../../../docs/spec/fields/log.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Indexed, Moved, Markers, Status } from "../../../../docs/spec/sync/peers.yaml";
import type { Folded, Hosted as HostedReset } from "../../../../docs/spec/sync/reset.md";
import type { Ahead, Wait } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Stale, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Verdicts } from "../../../../docs/spec/fields/merge.yaml";
import type { Renewed } from "../../../../docs/spec/fields/feeds.yaml";

export const experimental_reuseContext = true;

/** {@link Verdicts} */
const verdictsValidator = () =>
  pagedValidator(
    v.object({
      counter: v.number(),
      held: v.optional(judgedValidator()),
      bare: v.optional(pagedValidator(bareValidator())),
    }),
  );

const rowValidator = () =>
  v.object({
    field: v.string(),
    rowId: v.string(),
    name: v.string(),
    records: v.bytes(),
    last: v.number(),
    /** docs/spec/fields/log.yaml, Cursor */
    seq: v.number(),
    wake: v.string(),
    pair: v.optional(pairValidator()),
    seed: v.optional(v.string()),
    kept: v.optional(keptValidator()),
    /** docs/spec/sync/auth/partitions.yaml, Partition */
    principal: v.optional(v.string()),
  });

/** {@link Moved} */
const succeeded = async (
  db: QueryCtx["db"],
  answers: Answers,
  writer: string,
  field: string,
): Promise<Infer<ReturnType<typeof nextValidator>> | undefined> => {
  const next = await Ancestry.next(db, writer);
  if (next === undefined) return undefined;
  const hex = next.writer.hex;
  const status = (await answers.status(hex, field)) ?? null;
  const ready = await answers.ready(hex);
  const index = await answers.index(field, hex);
  return {
    writer: hex,
    from: next.from,
    status,
    ...(ready === undefined ? {} : { ready }),
    ...(index === undefined ? {} : { index }),
  };
};

const shippedValidator = () =>
  startedValidator().extend({
    nested: v.array(
      v.object({
        address: v.array(v.string()),
        router: v.bytes(),
        directory: v.optional(v.bytes()),
        /** docs/spec/fields/kinds.yaml, Composed */
        docs: v.optional(v.array(v.object({ inc: v.number(), chunk: v.bytes() }))),
        maps: v.optional(v.array(v.bytes())),
      }),
    ),
  });

const shipped = (
  answer: Extract<Chunks, { kind: "started" }>,
): Infer<ReturnType<typeof shippedValidator>> => ({
  kind: "started",
  control: answer.control,
  seed: answer.seed,
  ...(answer.seeded === undefined ? {} : { seeded: answer.seeded }),
  row: answer.row,
  router: stored(answer.router),
  ...(answer.directory === undefined ? {} : { directory: stored(answer.directory) }),
  nested: answer.nested.map((each) => ({
    address: [...each.address],
    router: stored(each.router),
    ...(each.directory === undefined ? {} : { directory: stored(each.directory) }),
    ...(each.docs === undefined
      ? {}
      : { docs: each.docs.map((doc) => ({ inc: doc.inc, chunk: stored(doc.chunk) })) }),
    ...(each.maps === undefined ? {} : { maps: each.maps.map(stored) }),
  })),
  chunks: answer.chunks.map((each) => ({ inc: each.inc, chunk: stored(each.chunk) })),
  maps: answer.maps.map(stored),
  ...(answer.retired === undefined ? {} : { retired: answer.retired }),
  ...(answer.own === undefined ? {} : { own: answer.own }),
  ...(answer.members === undefined ? {} : { members: [...answer.members] }),
  status: answer.status ?? null,
  ...(answer.raw === undefined ? {} : { raw: answer.raw }),
});

/** {@link Snapshot} */
export const check = query({
  get args() {
    return {
      field: v.string(),
      kind: kindValidator(),
      writer: v.string(),
      digest: v.string(),
      ops: v.array(v.bytes()),
      whole: v.optional(v.boolean()),
    };
  },
  get returns() {
    return snapValidator();
  },
  handler: (ctx, args) =>
    new Check(new ConvexReads(ctx)).read({ ...args, kind: ensureKind(args.kind) }),
});

/** {@link Hold}, {@link Uncharged} */
export const view = internalQuery({
  get args() {
    return {
      writer: v.string(),
      whole: v.boolean(),
      fields: pagedValidator(
        v.object({
          field: v.string(),
          rowId: v.string(),
          kind: kindValidator(),
          digest: v.string(),
          ops: v.array(v.bytes()),
          unstarted: v.optional(v.boolean()),
        }),
      ),
    };
  },
  get returns() {
    return v.object({
      snaps: pagedValidator(snapValidator()),
      writer: snapValidator(),
      /** docs/spec/sync/reset.md, Pushed */
      stood: stoodValidator(),
      at: v.int64(),
    });
  },
  handler: async (ctx, { writer, whole, fields: pages }) => {
    const fields = Paged.decode(pages);
    const db = new Reserved(ctx.db, new Meter(ctx));
    const check = new Check(
      new ConvexReads({ ...ctx, db }, new Map(fields.map(({ field, rowId }) => [field, rowId]))),
    );
    const written = await check.writer(writer);
    const { row } = await Contract.open(ctx.db);
    const stood =
      row === null
        ? null
        : {
            wire: row.wire,
            status: row.status,
            ...(row.secret === undefined ? {} : { secret: row.secret }),
          };
    const snaps: Snap[] = [];
    for (const asked of fields) {
      const snap = await check
        .field({ ...asked, kind: ensureKind(asked.kind), writer, whole })
        .catch(Reserved.spent);
      if (snap === undefined) break;
      snaps.push(snap);
      db.passed();
    }
    return { snaps: Paged.encode(snaps), writer: written, stood, at: ctx.meta.getSnapshotTs() };
  },
});

/** {@link Snapshot} */
export const admitted = query({
  get args() {
    return { writer: v.string() };
  },
  get returns() {
    return v.union(v.null(), v.number());
  },
  handler: async (ctx, args) => (await new ConvexReads(ctx).admission(args.writer))?.logged ?? null,
});

/** {@link Snapshot} */
export const bodies = query({
  get args() {
    return {
      field: v.string(),
      incs: v.array(v.number()),
      version: versionValidator(),
      /** docs/spec/fields/kinds.yaml, Composed */
      address: v.optional(v.array(v.string())),
    };
  },
  get returns() {
    return v.union(v.null(), v.array(v.any()));
  },
  handler: async (ctx, args) => {
    const docs = await new FurtherReads(new ConvexReads(ctx)).bodies(
      args.field,
      args.incs,
      args.version,
      args.address,
    );
    return docs === undefined ? null : [...docs];
  },
});

export const log = mutation({
  get args() {
    return {
      writer: v.string(),
      rows: pagedValidator(rowValidator()),
      forget: pagedValidator(v.id("chunkMarkers")),
      deployed: v.optional(v.number()),
      held: v.optional(v.number()),
      trusted: v.optional(v.object({ logged: v.union(v.null(), v.number()), stamp: v.string() })),
      verdicts: v.optional(verdictsValidator()),
      marked: v.optional(v.literal(true)),
    };
  },
  get returns() {
    return pagedValidator(v.id("chunkRows"));
  },
  handler: async (ctx, { verdicts, rows, forget, marked, ...args }) => {
    const store = new ConvexStore(ctx);
    const decoded = Paged.decode(rows);
    if (marked === true)
      return Paged.encode(await new Log(store, store).insert(args.writer, decoded));
    const admissions = new Admissions(ctx, undefined);
    await (await admissions.receipts(args.writer)).hold(Paged.decode(verdicts ?? []));
    const stood = args.trusted === undefined || (await new Stamp(ctx.db).since(args.trusted.stamp));
    const ids = await new Log(store, admissions).write(
      { ...args, rows: decoded, forget: Paged.decode(forget) },
      stood,
    );
    // docs/spec/mutations/admission.yaml, Slot
    await admissions.file();
    await admissions.close();
    return Paged.encode(ids);
  },
});

/** {@link Slice}, {@link Settled}, {@link Folded} */
export const fold = mutation({
  get args() {
    return {
      ...askedValidator(),
      cut: v.optional(v.object({ ts: v.int64(), seq: v.number() })),
      refused: v.optional(v.string()),
    };
  },
  get returns() {
    return heldValidator(v.any());
  },
  handler: async (ctx, { refused, room, ...args }): Promise<Answer> => {
    const reset = await Reset.settles(ctx.db, args.field);
    if (!reset.folds) return { kind: "idle" };
    // docs/spec/sync/peers.yaml, Folded
    if (room !== undefined)
      throw hostedError("EMBEDDED_INVARIANT", "an orphaned log's fold names no room");
    const folding = new Folder(new ConvexStore(ctx), undefined);
    const answer = await folding
      .run({ ...args, kind: ensureKind(args.kind) }, undefined, Folder.flip(refused))
      .catch((error: unknown) => {
        if (error instanceof EmbeddedInvariantError)
          throw new ConvexError({ code: "EMBEDDED_INVARIANT", embeddedFlip: true });
        throw error;
      });
    await Reset.wake(ctx, reset.waits);
    return answer;
  },
});

const draftedValidator = () =>
  v.union(
    v.object({ kind: v.literal("insert"), table: v.string(), id: v.string(), doc: v.any() }),
    v.object({
      kind: v.literal("patch"),
      table: v.string(),
      id: v.string(),
      set: v.any(),
      unset: v.array(v.string()),
    }),
    v.object({ kind: v.literal("delete"), table: v.string(), id: v.string() }),
  );

/** {@link Hold}, {@link Draft}, {@link Uncharged} */
export const drafted = internalQuery({
  get args() {
    return {
      fields: pagedValidator(heldFieldValidator()),
      room: v.object({ bytesWritten: v.number(), documentsWritten: v.number() }),
    };
  },
  get returns() {
    return v.object({
      full: v.boolean(),
      answers: pagedValidator(
        v.object({ folded: heldValidator(v.optional(v.any())), held: v.boolean() }),
      ),
      taken: pagedValidator(
        v.array(
          v.object({
            writer: v.string(),
            counter: v.number(),
            reference: v.optional(v.bytes()),
          }),
        ),
      ),
      writes: pagedValidator(draftedValidator()),
      flips: pagedValidator(
        v.object({ writer: v.string(), counter: v.number(), code: v.string() }),
      ),
      reserve: v.object({ bytesWritten: v.number(), documentsWritten: v.number() }),
      written: v.object({ bytes: v.number(), documents: v.number() }),
    });
  },
  handler: async (ctx, { fields: pages, room }) => {
    const fields = Paged.decode(pages);
    const meter = new Meter(ctx);
    const db = new Reserved(ctx.db, meter);
    const frames = new Frames(db);
    const own = await meter.residual();
    const answers: HeldFolds["answers"][number][] = [];
    const taken: HeldFolds["taken"][number][] = [];
    const writes: Draft["writes"] = [];
    const flips: Draft["flips"][number][] = [];
    const reserve = { bytesWritten: 0, documentsWritten: 0 };
    const written = { documents: 0, bytes: 0 };
    let full = false;
    for (let at = 0; at < fields.length;) {
      const rowId = fields[at]?.rowId;
      let end = at;
      while (end < fields.length && fields[end]?.rowId === rowId) end += 1;
      const draft = new Draft(
        { ...ctx, db },
        new Map(fields.slice(at, end).map(({ field, rowId }) => [field, rowId])),
        // docs/spec/runtime/limits/transactions.yaml, Ranged
        Meter.plus(reserve, {
          bytesWritten: own.bytesWritten - room.bytesWritten + written.bytes,
          documentsWritten: own.documentsWritten - room.documentsWritten + written.documents,
        }),
      );
      const row = await new Holder(draft, frames)
        .run(Paged.encode(fields.slice(at, end)))
        .catch(Reserved.spent);
      if (row === undefined) break;
      if ((await meter.shortfall(Meter.plus(draft.held, row.reserve))) !== undefined) {
        full = true;
        break;
      }
      written.documents += draft.written.documents;
      written.bytes += draft.written.bytes;
      answers.push(...row.answers);
      taken.push(...row.taken);
      writes.push(...draft.writes);
      flips.push(...draft.flips);
      reserve.bytesWritten += row.reserve.bytesWritten;
      reserve.documentsWritten += row.reserve.documentsWritten;
      db.passed();
      at = end;
    }
    return {
      answers: Paged.encode(answers),
      taken: Paged.encode(taken),
      writes: Paged.encode(writes),
      flips: Paged.encode(flips),
      reserve,
      written,
      full,
    };
  },
});

/** {@link Hold}, {@link Slice}, {@link Stale} */
export const backlog = query({
  get args() {
    return { table: v.string(), rowId: v.string() };
  },
  get returns() {
    return v.object({ ts: v.int64(), seq: v.number(), rows: v.number(), at: v.int64() });
  },
  handler: async (ctx, { table, rowId }) => {
    const control = await new Controls(ctx.db).row(table, rowId);
    const through = control === null ? ORIGIN : Controls.through(control);
    const last = await ctx.db
      .query("chunkRows")
      .withIndex("by_row", (q) => q.eq("rowId", rowId))
      .order("desc")
      .first();
    const past = await ctx.db
      .query("chunkRows")
      .withIndex("by_row", (q) => q.eq("rowId", rowId).gte("ts", through.ts))
      .take(ROWS + 1);
    const rows = past.filter((row) => pastOrder(logPast(row), through) > 0).length;
    return { ...(last === null ? through : logPast(last)), rows, at: ctx.meta.getSnapshotTs() };
  },
});

/** {@link Owed}, {@link Wedged}, {@link Hold} */
export const passed = query({
  get args() {
    return { table: v.string(), rowId: v.string(), ts: v.int64(), seq: v.number() };
  },
  get returns() {
    return v.union(v.literal("through"), v.literal("wedged"), v.null());
  },
  handler: async (ctx, { table, rowId, ts, seq }) => {
    const control = await new Controls(ctx.db).row(table, rowId);
    if (control?.link.kind === "wedged") return "wedged";
    if (Controls.narrowed(control)) return null;
    if (control !== null && pastOrder(Controls.through(control), { ts, seq }) >= 0)
      return "through";
    // {@link Slice}
    const from = control?.through?.ts;
    const first = await ctx.db
      .query("chunkRows")
      .withIndex("by_row", (q) =>
        from === undefined
          ? q.eq("rowId", rowId).lte("ts", ts)
          : q.eq("rowId", rowId).gte("ts", from).lte("ts", ts),
      )
      .first();
    return first === null || pastOrder(logPast(first), { ts, seq }) > 0 ? "through" : null;
  },
});

export type HostedField =
  | "unchanged"
  | {
      folded: Held;
      row: { writer: string; index: number; records: ArrayBuffer };
      outweighed?: true;
    };

/** {@link Hold} */
export const hostingFieldValidator = () =>
  v.object({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    kind: kindValidator(),
    value: v.any(),
    rest: v.number(),
    entry: v.optional(versionValidator()),
    written: v.any(),
    framed: framedValidator(),
  });

/** docs/spec/runtime/limits/transactions.yaml, Ranged */
export const owedValidator = () =>
  v.object({ bytesWritten: v.optional(v.number()), documentsWritten: v.optional(v.number()) });

export const hostedFieldValidator = () =>
  v.union(
    v.literal("unchanged"),
    v.object({
      folded: heldValidator(v.optional(v.any())),
      row: v.object({ writer: v.string(), index: v.number(), records: v.bytes() }),
      /** docs/spec/fields/merge.yaml, Floor */
      outweighed: v.optional(v.literal(true)),
    }),
  );

/** {@link Hold}; {@link HostedLaw} */
export const hostedFields = async (
  ctx: MutationCtx,
  fields: readonly Infer<ReturnType<typeof hostingFieldValidator>>[],
  owing?: Infer<ReturnType<typeof owedValidator>>,
): Promise<HostedField[]> => {
  if (fields.length === 0) return [];
  const out: HostedField[] = [];
  const patched = new Patched();
  const folders: Folder[] = [];
  let owed: Partial<Usage> = owing ?? {};
  const store = new ConvexStore(ctx, new Map(fields.map(({ field, rowId }) => [field, rowId])));
  for (const { rest, framed, ...args } of fields) {
    const hosted = { ...args, kind: ensureKind(args.kind) };
    const read = await store.head(args.field);
    const written = await new Host(store).write(hosted, read);
    const patch = {
      name: args.name,
      kind: hosted.kind,
      value: args.value,
      entry: args.entry,
      framed,
    };
    if (typeof written === "string") {
      owed = Meter.plus(owed, patched.add({ ...patch, restored: false }, { kind: "idle" }));
      out.push(written);
      continue;
    }
    const { field, table, rowId, name, value, entry } = args;
    const folding = new Folder(store);
    folders.push(folding);
    const folded = await folding.fold(
      {
        field,
        table,
        rowId,
        name,
        kind: hosted.kind,
        value,
        rest,
        ...(entry === undefined ? {} : { entry }),
        own: [written],
      },
      read,
    );
    const index = folding.named(written.writer);
    if (!folding.held || index === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a hosted run's row its field's fold did not take");
    const restored = folded.kind === "folded" && folded.entered && !folded.shown;
    owed = Meter.plus(owed, patched.add({ ...patch, restored }, folded));
    out.push({
      folded:
        folded.kind === "folded" && folded.shown && folding.unmoved()
          ? Folder.kept(folded)
          : folded,
      row: { writer: written.writer, index, records: written.records },
      ...(owing === undefined && folding.outweighed ? { outweighed: true as const } : {}),
    });
  }
  if (owing === undefined) await Folder.leave(folders);
  else await Folder.close(folders, owed);
  return out;
};

/** {@link Hold}; {@link HostedLaw}; {@link HostedReset}; docs/spec/sync/reset.md, Minted */
export const hosted = mutation({
  get args() {
    return {
      fields: v.array(hostingFieldValidator()),
      handles: v.optional(handlesValidator()),
    };
  },
  get returns() {
    return v.union(
      v.literal("reset"),
      v.object({ reminting: v.number() }),
      v.array(hostedFieldValidator()),
    );
  },
  handler: async (
    ctx,
    { fields, handles },
  ): Promise<"reset" | { reminting: number } | HostedField[]> => {
    if (!(await Stamp.stands(ctx, handles))) {
      const reminting = await Stamp.reminting(ctx.db);
      return reminting === undefined ? "reset" : { reminting: reminting.index ?? 0 };
    }
    return await hostedFields(ctx, fields);
  },
});

/** {@link Patch} */
export const kept = query({
  get args() {
    return { field: v.string(), version: versionValidator(), seed: v.optional(v.string()) };
  },
  get returns() {
    return v.union(v.null(), v.array(v.bytes()));
  },
  handler: async (ctx, { field, version, seed }) => {
    const reads = new ConvexReads(ctx);
    const head = await reads.head(field);
    if (head === null || (seed === undefined && sameVersion(head.version, version))) return [];
    const docs = await reads.folds(field, seed === undefined ? version.counter : -1);
    const at = seed === undefined ? version : Folds.rendered(docs, head, seed);
    if (at === undefined) return null;
    if (sameVersion(head.version, at)) return [];
    const past = seed === undefined ? docs : docs.filter((doc) => doc.counter > at.counter);
    const folds = Folds.reached(past, at, head.version);
    return folds?.map(({ records }) => stored(records)) ?? null;
  },
});

const answered = () =>
  v.union(
    v.object({ kind: v.literal("unstarted") }),
    shippedValidator().extend({ adopted: v.boolean() }),
    followedValidator(),
    refusedFollowValidator(),
    renewedFollowValidator(),
  );

const wired = (answer: Chunks): Infer<ReturnType<typeof answered>> => {
  if (answer.kind === "unstarted") return answer;
  if (answer.kind === "followed")
    return {
      ...answer,
      members: answer.members === undefined ? undefined : [...answer.members],
      status: answer.status ?? null,
      folds: answer.folds.map((fold) => ({
        counter: fold.counter,
        nonce: fold.nonce,
        next: fold.next,
        records: stored(fold.records),
        entries: stored(fold.entries),
      })),
    };
  return { ...shipped(answer), adopted: answer.adopted };
};

/** {@link Follow}, {@link Wait}, {@link Renewed} */
export const follow = query({
  get args() {
    return {
      identity: v.optional(v.string()),
      writer: v.optional(v.string()),
      rows: v.array(
        v.object({
          owner: v.object({ table: v.string(), rowId: v.string() }),
          fields: v.array(
            v.object({
              field: v.string(),
              name: v.string(),
              upTo: v.optional(v.int64()),
              cap: v.optional(v.string()),
              kind: kindValidator(),
              value: v.any(),
              entry: v.optional(versionValidator()),
              version: v.optional(versionValidator()),
              /** docs/spec/sync/peers.yaml, Placed */
              members: v.optional(v.array(v.string())),
            }),
          ),
        }),
      ),
    };
  },
  get returns() {
    return v.object({ rows: v.array(v.array(answered())), costliest: readValidator() });
  },
  handler: async (ctx, args) => {
    const capabilities = await Capabilities.open(ctx.db);
    const meter = new Meter(ctx);
    const db = new Reserved(ctx.db, meter);
    const reads = new ConvexReads(
      { ...ctx, db },
      new Map(
        args.rows.flatMap(({ owner, fields }) =>
          fields.map(({ field }) => [field, owner.rowId] as const),
        ),
      ),
    );
    const answers = new Answers(reads);
    const rows = [];
    let costliest: Partial<Usage> = {};
    for (const row of args.rows) {
      const metrics = await meter.metrics();
      const out = [];
      try {
        for (const asked of row.fields) {
          const owner = { ...row.owner, name: asked.name };
          const bound = await capabilities.bound(reads, args.identity, owner, asked);
          if (bound.kind !== "read") {
            out.push(bound);
            continue;
          }
          out.push(
            wired(
              await answers.chunks(
                asked.field,
                ensureKind(asked.kind),
                asked.value,
                asked.entry,
                asked.version,
                args.writer,
                [],
                undefined,
                asked.members,
              ),
            ),
          );
        }
      } catch (error) {
        Reserved.spent(error);
        break;
      }
      rows.push(out);
      costliest = Meter.most(costliest, Meter.usage(metrics), await meter.used());
      db.passed();
    }
    return {
      rows,
      costliest: {
        databaseQueries: costliest.databaseQueries ?? 0,
        documentsRead: costliest.documentsRead ?? 0,
        bytesRead: costliest.bytesRead ?? 0,
      },
    };
  },
});

/** {@link Indexed}, {@link Moved}, {@link Status} */
export const status = query({
  get args() {
    return { writer: v.string(), field: v.string(), record: v.optional(v.number()) };
  },
  get returns() {
    return statusAnswerValidator();
  },
  handler: async (ctx, args) => {
    const answers = new Answers(new ConvexReads(ctx));
    const status = (await answers.status(args.writer, args.field)) ?? null;
    if (args.record === undefined) return { status };
    const index = await answers.index(args.field, args.writer);
    const next = await succeeded(ctx.db, answers, args.writer, args.field);
    return {
      status,
      ...(index === undefined ? {} : { index }),
      ...(next === undefined ? {} : { next }),
    };
  },
});

/** {@link Ahead}, {@link Wait}, {@link Markers} */
export const markers = query({
  get args() {
    return {
      writer: v.union(v.object({ current: v.string() }), v.object({ member: v.string() })),
    };
  },
  get returns() {
    return markersValidator({ _id: v.id("chunkMarkers") });
  },
  handler: async (ctx, args) => {
    const answers = new Answers(new ConvexReads(ctx));
    const writer = "current" in args.writer ? args.writer.current : args.writer.member;
    const markers = (await answers.markers(writer)).map((marker) => ({
      _id: marker._id,
      field: marker.field,
      flipped: marker.flipped,
    }));
    // docs/spec/sync/reclaim.yaml, Ahead
    if ("current" in args.writer) return { markers };
    return { markers, ...(await answers.standing(writer)) };
  },
});
