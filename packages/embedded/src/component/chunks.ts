import { ConvexError, type Infer, type ObjectType, v } from "convex/values";

import { internal } from "./_generated/api";
import { EmbeddedInvariantError, hostedError, inadmissible } from "../lib/error";
import { DocumentSize } from "../lib/size";
import type { Usage } from "../lib/limit";
import { internalQuery, mutation, query, type QueryCtx } from "./server";
import { Answers, type Chunks } from "./chunked/answer";
import { keptValidator } from "./chunked/applied";
import { Check } from "./chunked/check";
import { FurtherReads } from "./chunked/further";
import { type Answer, Folder, type Roomed } from "./chunked/fold";
import { Host, type Viewed } from "./chunked/hosted";
import { Tabled } from "./chunked/pass";
import { Log } from "./chunked/log";
import { type Snap, snapValidator } from "./chunked/snapshot";
import { ConvexReads } from "./chunked/reads";
import { ConvexStore, type Store, stored } from "./chunked/store";
import { Draft } from "./chunked/draft";
import { Frames } from "./frames";
import { Records } from "./chunked/records";
import { ensureKind, kindValidator } from "./chunked/kind";
import { Folds } from "./chunked/folds";
import { pairValidator, sameVersion, versionValidator } from "./chunked/version";
import { bareValidator, judgedValidator } from "./sequenced/answers";
import { Paged, pagedValidator } from "../server/paged";
import { Patched } from "./chunked/patched";
import { Ancestry } from "./sequenced/ancestry";
import { Capabilities } from "./sequenced/capabilities";
import { Receipts } from "./sequenced/receipts";
import { Meter } from "./meter";
import { handlesValidator } from "./handles";
import { Reset } from "./reset";
import { Stamp } from "./stamp";
import { Controls } from "./sequenced/controls";
import { Log as Logged, ORIGIN } from "./sequenced/log";
import { ROWS } from "./chunked/fold";
import { nextValidator, statusAnswerValidator, statusValidator } from "./status";
import type {
  Behind,
  Follow,
  Hold,
  Hosted as HostedLaw,
  Isolated,
  Owed,
  Settled,
  Slice,
  Snapshot,
  Wedged,
} from "../../../../docs/spec/fields/log.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Unnamed, Write } from "../../../../docs/spec/fields/hosted.yaml";
import { Room } from "./room";
import type { Indexed, Moved, Released } from "../../../../docs/spec/sync/peers.yaml";
import type { Folded, Hosted as HostedReset } from "../../../../docs/spec/sync/reset.md";
import type { Ahead, Wait } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Verdicts } from "../../../../docs/spec/fields/merge.yaml";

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
    /** Its key in its transaction: the counter of the call's first record it holds plus one
     * (docs/spec/fields/log.yaml, Cursor). */
    seq: v.number(),
    wake: v.string(),
    pair: v.optional(pairValidator()),
    seed: v.optional(v.string()),
    kept: v.optional(keptValidator()),
    /** docs/spec/sync/auth/partitions.yaml, Partition */
    principal: v.optional(v.string()),
  });

/** {@link Hold} */
const ownedValidator = () =>
  v.object({
    writer: v.string(),
    records: v.bytes(),
    seed: v.optional(v.string()),
    pair: v.optional(pairValidator()),
    principal: v.optional(v.string()),
  });

const askedValidator = () => ({
  field: v.string(),
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
  kind: kindValidator(),
  value: v.optional(v.any()),
  rest: v.number(),
  entry: v.optional(versionValidator()),
  own: v.optional(v.array(ownedValidator())),
  /** The room the row is in, by its audience row's id: the fold's unit takes its marks and its
   * cell's source, and each record ranks by its frame of that room (docs/spec/sync/peers.yaml,
   * Ranked). */
  room: v.optional(v.string()),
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
  v.object({
    kind: v.literal("started"),
    control: versionValidator(),
    seed: v.string(),
    seeded: v.optional(versionValidator()),
    row: v.object({ version: v.optional(versionValidator()), digest: v.string() }),
    router: v.bytes(),
    directory: v.optional(v.bytes()),
    nested: v.array(
      v.object({
        address: v.array(v.string()),
        router: v.bytes(),
        directory: v.optional(v.bytes()),
      }),
    ),
    chunks: v.array(v.object({ inc: v.number(), chunk: v.bytes() })),
    maps: v.array(v.bytes()),
    own: v.optional(v.number()),
    members: v.optional(
      v.array(
        v.object({
          writer: v.string(),
          status: v.union(v.null(), statusValidator()),
          ready: v.optional(v.number()),
          index: v.optional(v.number()),
          next: v.optional(nextValidator()),
          sealed: v.optional(v.literal(true)),
        }),
      ),
    ),
    status: v.union(v.null(), statusValidator()),
    raw: v.optional(v.any()),
  });

/** {@link Follow} */
const followedValidator = () =>
  shippedValidator()
    .omit("kind", "router", "directory", "nested", "chunks", "maps", "raw")
    .extend({
      kind: v.literal("followed"),
      folds: v.array(
        v.object({
          counter: v.number(),
          nonce: v.string(),
          next: v.number(),
          records: v.bytes(),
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
  })),
  chunks: answer.chunks.map((each) => ({ inc: each.inc, chunk: stored(each.chunk) })),
  maps: answer.maps.map(stored),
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

/** {@link Behind}, {@link Uncharged} */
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
      stamp: v.string(),
      at: v.int64(),
    });
  },
  handler: async (ctx, { writer, whole, fields: pages }) => {
    const fields = Paged.decode(pages);
    const check = new Check(
      new ConvexReads(ctx, new Map(fields.map(({ field, rowId }) => [field, rowId]))),
    );
    const written = await check.writer(writer);
    const stamp = await new Stamp(ctx.db).version();
    const meter = new Meter(ctx);
    const snaps: Snap[] = [];
    let costliest: Partial<Usage> = {};
    for (const asked of fields) {
      const metrics = await meter.metrics();
      if (snaps.length > 0 && Meter.short(metrics, costliest) !== undefined) break;
      snaps.push(await check.field({ ...asked, kind: ensureKind(asked.kind), writer, whole }));
      costliest = Meter.most(costliest, Meter.usage(metrics), await meter.used());
    }
    return { snaps: Paged.encode(snaps), writer: written, stamp, at: ctx.meta.getSnapshotTs() };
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
    return { field: v.string(), incs: v.array(v.number()), version: versionValidator() };
  },
  get returns() {
    return v.union(v.null(), v.array(v.any()));
  },
  handler: async (ctx, args) => {
    const docs = await new FurtherReads(new ConvexReads(ctx)).bodies(
      args.field,
      args.incs,
      args.version,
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
    const log = new Log(new ConvexStore(ctx));
    const decoded = Paged.decode(rows);
    if (marked === true) return Paged.encode(await log.insert(args.writer, decoded));
    await new Receipts(ctx.db, args.writer).hold(Paged.decode(verdicts ?? []));
    const stood = args.trusted === undefined || (await new Stamp(ctx.db).since(args.trusted.stamp));
    return Paged.encode(
      await log.write({ ...args, rows: decoded, forget: Paged.decode(forget) }, stood),
    );
  },
});

const foldedValidator = () =>
  v.union(
    v.object({ kind: v.literal("idle") }),
    v.object({
      kind: v.literal("folded"),
      value: v.any(),
      version: versionValidator(),
      shown: v.boolean(),
      entered: v.boolean(),
      records: v.number(),
      flipped: v.number(),
      more: v.boolean(),
    }),
    v.object({ kind: v.literal("collected"), flipped: v.number(), more: v.boolean() }),
  );

/** {@link Hold} */
const heldValidator = () =>
  v.union(
    v.object({ kind: v.literal("idle") }),
    v.object({
      kind: v.literal("folded"),
      value: v.optional(v.any()),
      version: versionValidator(),
      shown: v.boolean(),
      entered: v.boolean(),
      records: v.number(),
      flipped: v.number(),
      more: v.boolean(),
    }),
    v.object({ kind: v.literal("collected"), flipped: v.number(), more: v.boolean() }),
  );
type Held = Infer<ReturnType<typeof heldValidator>>;

/** {@link Slice}, {@link Settled}, {@link Isolated}, {@link Folded} */
export const fold = mutation({
  get args() {
    return {
      ...askedValidator(),
      cut: v.optional(v.object({ ts: v.int64(), seq: v.number() })),
      refused: v.optional(v.string()),
    };
  },
  get returns() {
    return foldedValidator();
  },
  handler: async (ctx, { refused, room, ...args }): Promise<Answer> => {
    const reset = await Reset.settles(ctx.db, args.field);
    if (!reset.folds) return { kind: "idle" };
    const rooms = new Room(ctx);
    const folding = new Folder(
      new ConvexStore(ctx),
      room === undefined ? undefined : { order: rooms, room },
    );
    const answer = await folding
      .run({ ...args, kind: ensureKind(args.kind) }, undefined, Folder.flip(refused))
      .catch((error: unknown) => {
        if (error instanceof EmbeddedInvariantError)
          throw new ConvexError({ code: "EMBEDDED_INVARIANT", embeddedFlip: true });
        throw error;
      });
    if (room !== undefined) await rooms.folded(args, folding.taken, room);
    await Reset.wake(ctx, reset.waits);
    return answer;
  },
});

const holdArgs = () => ({
  fields: pagedValidator(
    v.object({
      ...askedValidator(),
      unstarted: v.optional(v.literal(true)),
      named: v.optional(
        v.object({ writer: v.string(), index: v.number(), version: versionValidator() }),
      ),
      read: v.optional(v.any()),
      digest: v.optional(v.string()),
      viewed: v.optional(v.number()),
      moved: v.optional(v.literal(true)),
      left: v.optional(v.string()),
      framed: v.optional(
        v.object({
          row: v.string(),
          base: v.number(),
          stored: v.number(),
          absent: v.optional(v.literal(true)),
        }),
      ),
      logged: v.number(),
      cuts: v.optional(v.array(v.number())),
    }),
  ),
  keep: v.object({ bytes: v.number(), documents: v.number() }),
  marks: v.object({
    writer: v.string(),
    rows: pagedValidator(
      v.object({
        field: v.string(),
        rowId: v.string(),
        last: v.number(),
      }),
    ),
    forget: pagedValidator(v.id("chunkMarkers")),
    deployed: v.optional(v.number()),
    held: v.optional(v.number()),
    trusted: v.optional(v.object({ logged: v.union(v.null(), v.number()), stamp: v.string() })),
    verdicts: verdictsValidator(),
  }),
});
type HoldArgs = ObjectType<ReturnType<typeof holdArgs>>;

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
      fields: holdArgs().fields,
      room: v.object({ bytesWritten: v.number(), documentsWritten: v.number() }),
    };
  },
  get returns() {
    return v.object({
      full: v.boolean(),
      answers: pagedValidator(v.object({ folded: heldValidator(), held: v.boolean() })),
      taken: pagedValidator(v.array(v.object({ writer: v.string(), counter: v.number() }))),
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
    const frames = new Frames(ctx.db);
    const meter = new Meter(ctx);
    const answers: Awaited<ReturnType<typeof folds>>["answers"] = [];
    const taken: Awaited<ReturnType<typeof folds>>["taken"] = [];
    const writes: Draft["writes"] = [];
    const flips: Draft["flips"][number][] = [];
    const reserve = { bytesWritten: 0, documentsWritten: 0 };
    const written = { documents: 0, bytes: 0 };
    let costliest: Partial<Usage> = {};
    let full = false;
    for (let at = 0; at < fields.length;) {
      const rowId = fields[at]?.rowId;
      let end = at;
      while (end < fields.length && fields[end]?.rowId === rowId) end += 1;
      const metrics = await meter.metrics();
      if (at > 0 && Meter.short(metrics, costliest) !== undefined) break;
      const draft = new Draft(
        ctx,
        new Map(fields.slice(at, end).map(({ field, rowId }) => [field, rowId])),
      );
      const row = await folds(draft, frames, Paged.encode(fields.slice(at, end)), undefined);
      if (
        written.documents + draft.written.documents + row.reserve.documentsWritten >
          room.documentsWritten ||
        written.bytes + draft.written.bytes + row.reserve.bytesWritten > room.bytesWritten
      ) {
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
      costliest = Meter.most(costliest, Meter.usage(metrics), await meter.used());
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

/** {@link Hold}; docs/spec/fields/merge.yaml, Cut */
const folds = async (
  store: Store,
  order: Roomed,
  pages: HoldArgs["fields"],
  through: number | undefined,
  rendered?: Room,
) => {
  const fields = Paged.decode(pages);
  const answers = [];
  const patched = new Patched();
  const left = { bytes: 0, documents: 0 };
  const holds = new Map<string, { held: boolean; left: boolean }>();
  const taken: { writer: string; counter: number }[][] = [];
  for (const { unstarted, left: seated, framed, logged, cuts, room, ...field } of fields) {
    const cut = through === undefined ? undefined : cuts?.[through - 1];
    const asked =
      cut === undefined
        ? field
        : {
            ...field,
            own: field.own?.map((own) => ({
              ...own,
              records: stored(
                new Records(Records.decode(own.records, own.writer).records.slice(0, cut)).encode(
                  own.writer,
                ),
              ),
            })),
          };
    const kind = ensureKind(asked.kind);
    const folding = new Folder(store, room === undefined ? undefined : { order, room });
    const folded = await folding.run({ ...asked, kind }, unstarted === true ? null : undefined);
    if (room !== undefined) await rendered?.folded(asked, folding.taken, room);
    taken.push([...folding.taken]);
    const held = folding.held;
    const row = holds.get(asked.rowId) ?? { held: false, left: false };
    holds.set(asked.rowId, { held: row.held || held, left: row.left || !held });
    const told: Held =
      folded.kind === "folded" && folded.shown && folding.unmoved(seated)
        ? Folder.kept(folded)
        : folded;
    if (framed !== undefined)
      patched.add(
        {
          name: asked.name,
          kind,
          value: asked.value,
          entry: asked.entry,
          restored: seated !== undefined,
          framed,
        },
        told,
      );
    if (!held) {
      left.bytes += logged;
      left.documents += 1;
    }
    answers.push({ folded: told, held });
  }
  if ([...holds.values()].some((row) => row.held && row.left))
    throw new ConvexError({ embeddedUnheld: true });
  const crossed = DocumentSize.refusal(patched.largest);
  if (crossed !== undefined) throw inadmissible("limitExceeded", crossed);
  return {
    answers,
    taken,
    reserve: {
      bytesWritten: patched.bytes + left.bytes,
      documentsWritten: patched.documents + left.documents,
    },
  };
};

/** {@link Hold}, {@link Slice} */
export const backlog = query({
  get args() {
    return { table: v.string(), rowId: v.string() };
  },
  get returns() {
    return v.object({ ts: v.int64(), seq: v.number(), rows: v.number() });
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
    const rows = past.filter((row) => Logged.order(Logged.past(row), through) > 0).length;
    return { ...(last === null ? through : Logged.past(last)), rows };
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
    if (control !== null && Logged.order(Controls.through(control), { ts, seq }) >= 0)
      return "through";
    const first = await ctx.db
      .query("chunkRows")
      .withIndex("by_row", (q) => q.eq("rowId", rowId).lte("ts", ts))
      .first();
    return first === null || Logged.order(Logged.past(first), { ts, seq }) > 0 ? "through" : null;
  },
});

/** A hosted (c) run's write of one field: `S` read stale inside (build3.md §6); `unchanged` when
 * it writes what `S` renders. Its row is folded in this transaction by the field's fold, which
 * starts a field not started, as a push's hold folds its own ({@link Hold}), and answers the
 * folded value for the run to render; a fold that refuses the row, or does not take it, refuses
 * the run whole ({@link HostedLaw}). It reaches the state through the stamp alone: `reset` while a
 * reset runs, for the run to store what it wrote in its row ({@link HostedReset}), and once the
 * state is cleared the index the rows' items are minted again under, for the run to store its write
 * minted so (docs/spec/sync/reset.md, Minted). */
export const hosted = mutation({
  get args() {
    return {
      field: v.string(),
      table: v.string(),
      rowId: v.string(),
      name: v.string(),
      kind: kindValidator(),
      value: v.any(),
      rest: v.number(),
      entry: v.optional(versionValidator()),
      written: v.any(),
      seen: v.optional(v.number()),
      handles: v.optional(handlesValidator()),
    };
  },
  get returns() {
    return v.union(
      v.literal("unchanged"),
      v.literal("reset"),
      v.object({ folded: heldValidator() }),
      v.object({ reminting: v.number() }),
    );
  },
  handler: async (
    ctx,
    { rest, handles, ...args },
  ): Promise<"unchanged" | "reset" | { folded: Held } | { reminting: number }> => {
    if (!(await Stamp.stands(ctx, handles))) {
      const reminting = await Stamp.reminting(ctx.db);
      return reminting === undefined ? "reset" : { reminting: reminting.index ?? 0 };
    }
    const snap: Snap = await ctx.runQuery(
      internal.chunks.hostedState,
      { field: args.field, kind: args.kind, value: args.value },
      { useStaleSnapshot: true },
    );
    const hosted = { ...args, kind: ensureKind(args.kind) };
    const hosting = new Host(new ConvexStore(ctx));
    const written = await hosting.write(hosted, snap);
    if (typeof written === "string") return written;
    const { field, table, rowId, name, value, entry } = args;
    const folding = new Folder(new ConvexStore(ctx, new Map([[field, rowId]])));
    const folded = await folding.run({
      field,
      table,
      rowId,
      name,
      kind: hosted.kind,
      value,
      rest,
      ...(entry === undefined ? {} : { entry }),
      own: [written],
    });
    if (!folding.held)
      throw hostedError("EMBEDDED_INVARIANT", "a hosted run's row its field's fold did not take");
    return {
      folded:
        folded.kind === "folded" && folded.shown && folding.unmoved()
          ? Folder.kept(folded)
          : folded,
    };
  },
});

/** {@link Write} */
export const hostedView = query({
  get args() {
    return {
      fields: v.array(v.object({ field: v.string(), kind: kindValidator(), value: v.any() })),
    };
  },
  get returns() {
    return v.array(v.object({ counter: v.number(), value: v.optional(v.any()) }));
  },
  handler: async (ctx, args): Promise<Viewed[]> => {
    const reads = new ConvexReads(ctx);
    const out: Viewed[] = [];
    for (const { field, kind, value } of args.fields)
      out.push(await Host.view(reads, field, ensureKind(kind), value));
    return out;
  },
});

/** {@link Unnamed} */
export const unfolded = query({
  get args() {
    return { fields: v.array(v.string()) };
  },
  get returns() {
    return v.array(v.boolean());
  },
  handler: async (ctx, { fields }): Promise<boolean[]> => {
    const reads = new ConvexReads(ctx);
    return await Promise.all(fields.map(async (field) => await Host.unfolded(reads, field)));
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

export const hostedState = internalQuery({
  get args() {
    return { field: v.string(), kind: kindValidator(), value: v.any() };
  },
  get returns() {
    return snapValidator();
  },
  handler: (ctx, args) =>
    Host.read(new ConvexReads(ctx), args.field, ensureKind(args.kind), args.value),
});

export const tabled = query({
  get args() {
    return { table: v.string(), after: v.optional(v.string()), limit: v.number() };
  },
  get returns() {
    return v.array(v.string());
  },
  handler: (ctx, args) =>
    new Tabled(new ConvexReads(ctx)).fields(args.table, args.after, args.limit),
});

const answered = () =>
  v.union(
    v.object({ kind: v.literal("unstarted") }),
    shippedValidator().extend({ adopted: v.boolean() }),
    followedValidator(),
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
      })),
    };
  return { ...shipped(answer), adopted: answer.adopted };
};

/** {@link Follow}, {@link Wait} */
export const follow = query({
  get args() {
    return {
      identity: v.optional(v.string()),
      writer: v.optional(v.string()),
      fields: v.array(
        v.object({
          field: v.string(),
          upTo: v.optional(v.int64()),
          cap: v.optional(v.string()),
          kind: kindValidator(),
          value: v.any(),
          entry: v.optional(versionValidator()),
          version: v.optional(versionValidator()),
        }),
      ),
    };
  },
  get returns() {
    return v.array(answered());
  },
  handler: async (ctx, args) => {
    const capabilities = await Capabilities.open(ctx.db);
    const answers = new Answers(new ConvexReads(ctx));
    const out = [];
    for (const asked of args.fields) {
      capabilities.check(args.identity, asked.field, asked.upTo, asked.cap);
      out.push(
        wired(
          await answers.chunks(
            asked.field,
            ensureKind(asked.kind),
            asked.value,
            asked.entry,
            asked.version,
            args.writer,
          ),
        ),
      );
    }
    return out;
  },
});

/** {@link Indexed}, {@link Moved}, {@link Released} */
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

/** {@link Ahead}, {@link Wait}, {@link Released} */
export const markers = query({
  get args() {
    return { writer: v.string() };
  },
  get returns() {
    return v.object({
      markers: v.array(
        v.object({
          _id: v.id("chunkMarkers"),
          field: v.string(),
          flipped: v.array(v.object({ counter: v.number(), code: v.string() })),
        }),
      ),
      ready: v.optional(v.number()),
      clock: v.optional(v.number()),
      sealed: v.optional(v.literal(true)),
    });
  },
  handler: async (ctx, args) => {
    const answers = new Answers(new ConvexReads(ctx));
    const markers = (await answers.markers(args.writer)).map((marker) => ({
      _id: marker._id,
      field: marker.field,
      flipped: marker.flipped,
    }));
    return { markers, ...(await answers.standing(args.writer)) };
  },
});
