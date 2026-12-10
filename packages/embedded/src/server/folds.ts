/**
 * A push's reads and hold of a row's fields held as chunks (hybrid H): its stale `check`, which
 * reads the row's value beside the component's `S` on one snapshot, the chunks its correction needs
 * past it, and its hold, which folds each field in the push's write ({@link Hold}); the settle
 * folds them with the row's other collaborative fields (`settle.ts`, {@link Slice}).
 */
import {
  type FunctionArgs,
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
  type GenericQueryCtx,
  internalQueryGeneric,
  makeFunctionReference,
  type RegisteredQuery,
} from "convex/server";
import {
  ConvexError,
  type GenericId,
  type Infer,
  type ObjectType,
  type Value,
  v,
} from "convex/values";

import type { Adoption } from "../component/chunked/adoptions";
import type { Owned } from "../component/chunked/fold";
import { type Framed, Patched } from "../component/chunked/patched";
import type { Snap } from "../component/chunked/snapshot";
import { type Version, digest, versionValidator } from "../component/chunked/version";
import { ensureKind } from "../component/chunked/kind";
import type { Doc } from "../component/server";
import { hostedError } from "../lib/error";
import { Trial } from "../component/chunked/trial";
import type { Refused } from "../component/sequenced/answers";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { record as recordOf } from "../lib/record";
import type { Usage } from "../lib/limit";
import { Meter } from "../component/meter";
import { type Kind, Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import type { EmbeddedComponent } from "./define";
import type { Installation } from "./installation";
import { entryOf, Settles, valueOf } from "./settles";
import type { Seated as SeatedLaw } from "../../../../docs/spec/mutations/nested.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import { Transport } from "./transport";
import { Paged, pagedValidator } from "./paged";
import type { Born, Hold, Slice, Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type {
  Guarded,
  Replay,
  Room,
  Viewed,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Stale, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";

type Mutation = GenericMutationCtx<GenericDataModel>;

/** A field a hold folds: its place and kind, the call's own rows of it, and what the call read. */
interface Holds {
  place: Place;
  kind: Kind;
  own: Owned;
  stood?: number;
  level?: number;
  adoption?: Adoption;
  unstarted?: true;
  named?: { writer: string; index: number; version: Version };
  read: Value;
  /** {@link Hold} */
  digest: string;
  viewed?: number;
  /** {@link Hold} */
  leaves?: string;
  seat?: Seated;
  logged: number;
  /** For a trial of a run, the own records it keeps where the run commits its first `k + 1`
   * records, at `k`: the call's logged records and the run's records' through it. */
  cuts?: number[];
}

/** A field of {@link Holds} whose row stands, as the hold reads it. */
interface Held extends Omit<Holds, "seat"> {
  id: GenericId<string>;
  /** {@link Ranked}: the room the row is in, by its audience row's id, none for a row of none. */
  room?: string;
  value: Value;
  entries: Value | undefined;
  rest: number;
  seated?: { bytes: number };
  present: boolean;
  restore?: Value;
  left?: string;
}

type Query = GenericQueryCtx<GenericDataModel>;

type HoldArgs = FunctionArgs<EmbeddedComponent["chunks"]["hold"]>;
type Tried = HoldArgs["fields"][number][number];
/** A row a call hands its run, as the run reads it ({@link Stale}). */
interface HandedRow {
  readonly table: string;
  readonly rowId: string;
  readonly row: GenericDocument | null;
}
/** {@link Hold}: a run's trial as it crosses from its call ({@link Folds.crossing}). */
type Handoff = Omit<HoldArgs, "fields"> & {
  fields: (Omit<Tried, "value"> & { value?: Value; handed?: true })[][];
};

const MODULE = `${Transport.MODULE}/_settle`;
/** A version entry as the fold writes one, by its size: a counter and 8 random bytes in hex. */
const ENTRY: Version = { counter: 0, nonce: "0".repeat(16) };

export const placeArgs = () => ({
  field: v.string(),
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
});
export type Place = ObjectType<ReturnType<typeof placeArgs>>;

/** `digest`, the field's value as the call read its row on the stale snapshot, which the check
 * then reads no row for ({@link Snapshot}). */
const askedArgs = () =>
  v.object({
    ...placeArgs(),
    ops: v.array(v.bytes()),
    unstarted: v.optional(v.boolean()),
    digest: v.optional(v.string()),
  });

const checkArgs = () => ({
  writer: v.string(),
  whole: v.boolean(),
  fields: pagedValidator(askedArgs()),
});

/** What a push's check asks: its writer, and each field it reads, the fields of a row together. */
interface Ask {
  readonly writer: string;
  readonly whole: boolean;
  readonly fields: readonly Infer<ReturnType<typeof askedArgs>>[];
}

/** A held field's row as the check read it: its value of the field, its version entry, and its
 * size as Convex measures a read of it, which its hold reads again ({@link Replay}). */
export interface Stored {
  readonly value: Value;
  /** `value`'s digest, hashed once where the check read it. */
  readonly digest: string;
  readonly entry?: Version;
  readonly bytes: number;
}

export interface Checked {
  readonly fields: readonly (Stored & { readonly snap: Snap })[];
  /** The writer's documents, read once a call, which each field's `snap` stands beside
   * (`Snapshot.join`). */
  readonly writer: Snap;
  readonly at: bigint;
  /** The state's stamp on the snapshot (`Stamp.version`). */
  readonly stamp: string;
}

async function rowOf(ctx: Query, table: string, rowId: string): Promise<GenericDocument | null> {
  const id = ctx.db.normalizeId(table, rowId);
  return id === null ? null : await ctx.db.get(table, id);
}

/** {@link SeatedLaw}: a seat of a held field a run left in its row for the call's hold, which
 * stores over it the field's fold, or `base`, the value the row held before it, where it writes
 * none: `digest` is the value the run left; `row`, the row as the run left it, where no later run
 * of the call wrote it since, which the hold patches without reading it again. */
export interface Seated {
  readonly base: Value;
  readonly digest: string;
  readonly row?: { readonly rest: number; readonly entries?: Value; readonly bytes: number };
}

/** {@link Checked} as it crosses the call, its fields {@link Paged}: a field asked by its
 * `digest` answers its `S` alone. */
type Wire = Omit<Checked, "fields"> & {
  readonly fields: (Partial<Stored> & { readonly snap: Snap })[][];
};

export class Folds {
  static readonly CHECK = makeFunctionReference<
    "query",
    ObjectType<ReturnType<typeof checkArgs>>,
    Wire
  >(`${MODULE}:checking`);
  static readonly FURTHER = makeFunctionReference<
    "query",
    { field: string; incs: number[]; version: Version },
    Doc<"chunkBodies">[] | null
  >(`${MODULE}:further`);

  /** The push's `S` for each field of its call, with each row's value and entry, on one snapshot
   * and in one component read ({@link Snapshot}): of the fields first asked, those its meter holds,
   * each row read leaving the view a range for every field asked ({@link Uncharged}). */
  readonly checking: RegisteredQuery<
    "internal",
    ObjectType<ReturnType<typeof checkArgs>>,
    Promise<Wire>
  >;
  /** The chunks a push's correction needs past its check's, on its stale snapshot. */
  readonly further: RegisteredQuery<
    "internal",
    { field: string; incs: number[]; version: Version },
    Promise<Doc<"chunkBodies">[] | null>
  >;
  /** {@link Stale}: the rows a record named, in one read ({@link Room}); under `standing`, only
   * each row's `_id`, for a caller that asks only whether it stands. */
  readonly rows: RegisteredQuery<
    "internal",
    { rows: { table: string; id: string }[]; standing?: true },
    Promise<{ rows: (GenericDocument | null)[]; at: bigint }>
  >;

  constructor(installation: Pick<Installation, "component" | "kinds" | "loads">) {
    const { component } = installation;
    const viewing = installation.loads.of(component.chunks.view).databaseQueries ?? 0;
    const kindOf = ({ table, name }: { table: string; name: string }): Kind => {
      const kind = installation.kinds.get(table)?.get(name);
      if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
      return kind;
    };
    this.checking = internalQueryGeneric({
      get args() {
        return checkArgs();
      },
      handler: async (ctx: Query, { writer, whole, fields: pages }) => {
        const fields = Paged.decode(pages);
        const rows: (Stored | undefined)[] = [];
        const asked: {
          field: string;
          rowId: string;
          kind: Kind;
          digest: string;
          ops: ArrayBuffer[];
          unstarted?: boolean;
        }[] = [];
        const read = new Map<string, GenericDocument | null>();
        const room = (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining - viewing;
        for (const { field, table, rowId, name, ops, unstarted, digest: given } of fields) {
          const key = `${table}\u0000${rowId}`;
          const get = given === undefined && !read.has(key) ? 1 : 0;
          if (asked.length > 0 && read.size + get + asked.length + 1 > room) break;
          const kind = kindOf({ table, name });
          if (given !== undefined) {
            rows.push(undefined);
            asked.push({
              field,
              rowId,
              kind,
              digest: given,
              ops,
              ...(unstarted === undefined ? {} : { unstarted }),
            });
            continue;
          }
          const row = read.has(key) ? (read.get(key) ?? null) : await rowOf(ctx, table, rowId);
          read.set(key, row);
          const value = valueOf(row, name, kind);
          const entry = entryOf(row, name);
          const hashed = digest(value);
          rows.push({
            value,
            digest: hashed,
            ...(entry === undefined ? {} : { entry }),
            bytes: row === null ? 0 : DocumentSize.value(row),
          });
          asked.push({
            field,
            rowId,
            kind,
            digest: hashed,
            ops,
            ...(unstarted === undefined ? {} : { unstarted }),
          });
        }
        const why = Transport.BENCH_WHY;
        const before = why ? await ctx.meta.getTransactionMetrics() : undefined;
        const {
          snaps: answered,
          writer: written,
          stamp,
        }: { snaps: Snap[][]; writer: Snap; stamp: string } = await ctx.runQuery(
          component.chunks.view,
          {
            writer,
            whole,
            fields: Paged.encode(asked),
          },
        );
        const snaps = Paged.decode(answered);
        if (before !== undefined) {
          const after = await ctx.meta.getTransactionMetrics();
          Transport.why(
            "check",
            fields.length,
            after.documentsRead.used - before.documentsRead.used,
            after.bytesRead.used - before.bytesRead.used,
            snaps.reduce((bodies, snap) => bodies + snap.bodies.length, 0),
          );
        }
        return {
          fields: Paged.encode(snaps.map((snap, at) => ({ ...rows[at], snap }))),
          writer: written,
          at: ctx.meta.getSnapshotTs(),
          stamp,
        };
      },
    });
    this.rows = internalQueryGeneric({
      get args() {
        return {
          rows: v.array(v.object({ table: v.string(), id: v.string() })),
          standing: v.optional(v.literal(true)),
        };
      },
      handler: async (ctx: Query, { rows, standing }) => {
        const { databaseQueries, documentsRead } = await ctx.meta.getTransactionMetrics();
        const room = Math.max(1, Math.min(databaseQueries.remaining, documentsRead.remaining));
        return {
          rows: await Promise.all(
            rows.slice(0, room).map(async ({ table, id }) => {
              const held = ctx.db.normalizeId(table, id);
              const row = held === null ? null : await ctx.db.get(table, held);
              return row === null || standing !== true ? row : { _id: row._id };
            }),
          ),
          at: ctx.meta.getSnapshotTs(),
        };
      },
    });
    this.further = internalQueryGeneric({
      get args() {
        return { field: v.string(), incs: v.array(v.number()), version: versionValidator() };
      },
      handler: async (ctx: Query, args) => await ctx.runQuery(component.chunks.bodies, args),
    });
  }

  /** {@link Viewed}: what a field's check reads in the transaction past the contexts of its calls:
   * of a started field its stale snapshot left behind, its row, control, adoptions, the writer's
   * dictionary entry and unfolded rows, and a map's entries (`component/chunked/check.ts`). The
   * device's meter holds the same (`crates/kernel/src/handlers/meter.rs`, `CHECKED`). */
  static readonly CHECKED = 6;

  /** {@link Viewed}: the most one more field's check spends in the transaction: the contexts of
   * the settle module's `checking` and of the `chunks` module's view it calls, as the build
   * counted them ({@link Guarded}), and {@link CHECKED}. */
  static #field(
    this: void,
    installation: Pick<Installation, "component" | "loads">,
  ): Partial<Usage> {
    const { loads, component } = installation;
    return Meter.plus(Meter.plus(loads.of(Folds.CHECK), loads.of(component.chunks.view)), {
      databaseQueries: Folds.CHECKED,
      documentsRead: LIMITS.heldFieldDocumentsRead,
      bytesRead: LIMITS.heldFieldBytesRead,
    });
  }

  /** {@link Snapshot}: the push's check of `asking`, on its stale snapshot where `stale`; of the
   * `S` alone where `rows` hands each field's row as the stale snapshot read it, the
   * transaction's own, so the check reads no row in the transaction ({@link Replay}). Each read
   * answers the fields its meter held, the next reading on from there ({@link Uncharged}). Under
   * `reserve`, a check in the transaction holds it back ({@link Viewed}): each read runs under the
   * limits the transaction has left past it, and starts only while they hold one more field's
   * check, so the check answers the fields before the first it could not read and none past it. */
  static check(
    this: void,
    ctx: Pick<Mutation, "runQuery" | "meta">,
    installation: Pick<Installation, "component" | "loads">,
    asking: Ask,
    stale?: boolean,
    rows?: readonly (Stored | undefined)[],
  ): Promise<Checked>;
  static check(
    this: void,
    ctx: Pick<Mutation, "runQuery" | "meta">,
    installation: Pick<Installation, "component" | "loads">,
    asking: Ask,
    stale: boolean,
    rows: readonly (Stored | undefined)[] | undefined,
    reserve: Partial<Usage>,
  ): Promise<Checked | undefined>;
  static async check(
    this: void,
    ctx: Pick<Mutation, "runQuery" | "meta">,
    installation: Pick<Installation, "component" | "loads">,
    asking: Ask,
    stale = false,
    rows?: readonly (Stored | undefined)[],
    reserve?: Partial<Usage>,
  ): Promise<Checked | undefined> {
    const meter = new Meter(ctx);
    const field = Folds.#field(installation);
    const page = async (from: number) => {
      const args = {
        ...asking,
        fields: Paged.encode(
          asking.fields.slice(from, from + LIMITS.indexRanges).map((field, at) => {
            const row = rows?.[from + at];
            return row === undefined ? field : { ...field, digest: row.digest };
          }),
        ),
      };
      const { fields, ...checked } = await (stale
        ? ctx.runQuery(Folds.CHECK, args, { useStaleSnapshot: true })
        : reserve === undefined
          ? ctx.runQuery(Folds.CHECK, args)
          : ctx.runQuery(Folds.CHECK, args, {
              transactionLimits: await meter.residual(reserve),
            }));
      return { ...checked, fields: Paged.decode(fields) };
    };
    const room = async (): Promise<boolean> =>
      reserve === undefined ||
      Meter.short(await meter.metrics(), Meter.plus(reserve, field)) === undefined;
    if (!(await room())) return undefined;
    let checked = await page(0);
    const fields = [...checked.fields];
    let whole = fields.length === Math.min(asking.fields.length, LIMITS.indexRanges);
    while (fields.length < asking.fields.length && (reserve === undefined || whole)) {
      if (!(await room())) break;
      const from = fields.length;
      const next = await page(from);
      if (next.fields.length === 0 && reserve === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a call's check answered no field");
      fields.push(...next.fields);
      whole = next.fields.length === Math.min(asking.fields.length - from, LIMITS.indexRanges);
      if (next.at < checked.at) checked = next;
    }
    return {
      writer: checked.writer,
      at: checked.at,
      stamp: checked.stamp,
      fields: fields.map(({ value, digest: hashed, entry, bytes, snap }, at) => {
        const row = rows?.[at];
        if (row !== undefined) return { ...row, snap };
        if (value === undefined || hashed === undefined || bytes === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a call's check answered a field unread");
        return { value, digest: hashed, ...(entry === undefined ? {} : { entry }), bytes, snap };
      }),
    };
  }

  /** {@link Snapshot}: each of `places`' rows as the stale snapshot holds it, read in no
   * transaction, where that snapshot is the transaction's own; none where it is older. */
  static async stored(
    this: void,
    ctx: Pick<Mutation, "runQuery" | "meta">,
    installation: Pick<Installation, "kinds">,
    places: readonly Place[],
  ): Promise<Stored[] | undefined> {
    const keys = [
      ...new Map(
        places.map(({ table, rowId }) => [`${table}\u0000${rowId}`, { table, id: rowId }]),
      ).entries(),
    ];
    const { rows, at } = await Settles.read(
      ctx,
      keys.map(([, row]) => row),
    );
    if (at !== ctx.meta.getSnapshotTs()) return undefined;
    const read = new Map(keys.map(([key], k) => [key, rows[k] ?? null]));
    return places.map(({ table, rowId, name }) => {
      const kind = installation.kinds.get(table)?.get(name);
      if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
      const row = read.get(`${table}\u0000${rowId}`) ?? null;
      const entry = entryOf(row, name);
      const value = valueOf(row, name, kind);
      return {
        value,
        digest: digest(value),
        ...(entry === undefined ? {} : { entry }),
        bytes: row === null ? 0 : DocumentSize.value(row),
      };
    });
  }

  /** The bytes of `row` beside its value of `name` once {@link Folds.#shown} writes it: every
   * other field, the field's key and its version entry, as Convex measures a document. */
  static rest(this: void, row: GenericDocument | null, name: string): number {
    if (row === null) return 0;
    const entries: unknown = row.embedded;
    return DocumentSize.value({
      ...row,
      [name]: "",
      embedded: {
        ...(typeof entries === "object" && entries !== null ? entries : {}),
        [name]: ENTRY,
      },
    });
  }

  /** The row's field, where it {@link shows} and the hold answered it, and its version entry
   * over the row's `entries`, added to `patch`, the row's one patch. A value the hold left
   * unanswered is the one the row holds ({@link Hold}). */
  static #shown(
    patch: Record<string, Value>,
    place: Place,
    { present, kind }: { present: boolean; kind: Kind },
    entries: unknown,
    { value, version }: { value?: Value; version: Version },
  ): void {
    const held: unknown = patch.embedded ?? entries;
    patch.embedded = {
      ...(typeof held === "object" && held !== null ? held : {}),
      [place.name]: version,
    };
    if (value !== undefined && (present || !Values.equal(value, Schema.empty(kind) ?? null)))
      patch[place.name] = value;
  }

  /** {@link SeatedLaw}: a seat the call's hold does not store over, stored back to what its row
   * held before it, where the row still holds it. */
  static async unseat(this: void, ctx: Mutation, place: Place, seat: Seated): Promise<void> {
    const id = ctx.db.normalizeId(place.table, place.rowId);
    if (id === null) return;
    if (seat.row === undefined) {
      const row = await ctx.db.get(place.table, id);
      const value: unknown = row?.[place.name];
      if (value === undefined || digest(value) !== seat.digest) return;
    }
    await ctx.db.patch(place.table, id, { [place.name]: seat.base });
  }

  /** {@link Replay}: the bytes {@link Folds.hold} reads of `fields`' rows at most: each row's
   * document once where a field of it holds no seat with the row as its run left it, which the
   * hold then reads, and once for each field it patches into it, Convex measuring a patch's read of
   * its row whole: a seat's row at the size its run left it, any other at `bytes`, the size the
   * check read. */
  static reads(
    this: void,
    fields: readonly { place: Place; seat?: { row?: { bytes: number } }; bytes: number }[],
  ): number {
    const read = new Set<string>();
    let bytes = 0;
    for (const { place, seat, bytes: row } of fields) {
      const left = seat?.row?.bytes;
      bytes += left ?? row;
      const key = `${place.table}\u0000${place.rowId}`;
      if (left !== undefined || read.has(key)) continue;
      read.add(key);
      bytes += row;
    }
    return bytes;
  }

  /** Whether `error` is an unread throw, which ends the call rolled back whole. */
  static unread(this: void, error: unknown): boolean {
    return (
      error instanceof ConvexError && Reflect.get(Object(error.data), "embeddedUnread") === true
    );
  }

  /** {@link Hold}: a push that writes the rows of `fields` folds each in that write, its call's
   * own row `own` after the slice, which it then never logs. A fold that throws rolls all of them
   * back, leaving every row to the log and the settle the call wakes. Answers the chunks of each
   * field it showed that `answer` asks, and the fields whose own rows it folded. A field of a row a
   * record of the call inserted never reaches it: it is bare ({@link Born}). Each folds on `read`,
   * the value the call's check judged its records on, never on what the call's own runs left in
   * the row since ({@link Hold}). Each row is patched once, whatever fields of it the hold
   * shows, since Convex counts every patch's write at the row's whole size (convex-backend
   * `database/src/writes.rs` `Writes::update`), a seat's restore too, though it writes back what
   * the row held before the run: a hold that rolled back measures its restores and the log of
   * every field before it writes them, refusing the call typed where they would not fit
   * ({@link Replay}). */
  static async hold(
    ctx: Mutation,
    installation: Pick<Installation, "component" | "roomed" | "room">,
    fields: readonly Holds[],
    marks: FunctionArgs<EmbeddedComponent["chunks"]["hold"]>["marks"],
    keep: { bytes: number; documents: number },
  ): Promise<{ held: ReadonlySet<string>; marked: boolean }> {
    const out = { held: new Set<string>(), marked: false };
    const { holding, read, kept } = await Folds.#read(ctx, installation, fields, keep);
    if (holding.length === 0) return out;
    const framed = Folds.#frames(holding, read);
    const answers = await ctx
      .runMutation(installation.component.chunks.hold, {
        keep: kept,
        marks,
        fields: Paged.encode(holding.map((each) => Folds.#asked(each, framed))),
      })
      .catch((error: unknown) => {
        if (Folds.unread(error)) throw error;
        Transport.why("hold", "rolled");
        return undefined;
      });
    out.marked = answers !== undefined;
    if (answers === undefined) {
      const restored = new Patched();
      for (const each of holding)
        if (each.restore !== undefined)
          restored.add(
            {
              name: each.place.name,
              kind: each.kind,
              value: each.restore,
              entry: entryOf(
                each.entries === undefined ? null : { embedded: each.entries },
                each.place.name,
              ),
              restored: true,
              framed: framed(each),
            },
            { kind: "idle" },
          );
      Meter.held(await ctx.meta.getTransactionMetrics(), {
        bytesWritten: holding.reduce(
          (bytes, { logged }) => bytes + logged,
          restored.bytes + kept.bytes,
        ),
        documentsWritten: restored.documents + kept.documents + holding.length,
      });
    }
    const decoded = Paged.decode(answers ?? []);
    const patches = new Map<GenericId<string>, { table: string; patch: Record<string, Value> }>();
    const patchOf = (table: string, id: GenericId<string>): Record<string, Value> => {
      const held = patches.get(id) ?? { table, patch: {} };
      patches.set(id, held);
      return held.patch;
    };
    for (const [at, each] of holding.entries()) {
      const { place, id, present, kind, restore } = each;
      const answered = decoded[at];
      const folded = answered?.folded;
      if (answered !== undefined)
        Transport.why(
          "hold",
          `${place.table}.${place.name}`,
          answered.folded.kind,
          answered.folded.kind === "folded" && answered.folded.shown ? "shown" : "unshown",
        );
      if (answered?.held === true) out.held.add(place.field);
      if (folded?.kind === "folded" && folded.shown)
        Folds.#shown(patchOf(place.table, id), place, { present, kind }, each.entries, folded);
      else if (restore !== undefined) patchOf(place.table, id)[place.name] = restore;
    }
    for (const [id, { table, patch }] of patches) await ctx.db.patch(table, id, patch);
    return out;
  }

  /** {@link Hold}: of `fields`, those whose row stands, each with what the hold reads of its
   * row, the rows it read, and `keep` with the log of each field whose row is gone. */
  static async #read(
    ctx: Mutation,
    installation: Pick<Installation, "roomed" | "room">,
    fields: readonly Holds[],
    keep: { bytes: number; documents: number },
  ): Promise<{
    holding: Held[];
    read: Map<string, GenericDocument | null>;
    kept: { bytes: number; documents: number };
  }> {
    const holding: Held[] = [];
    const read = new Map<string, GenericDocument | null>();
    const kept = { ...keep };
    for (const { place, seat, ...rest } of fields) {
      const id = ctx.db.normalizeId(place.table, place.rowId);
      if (id === null) {
        kept.bytes += rest.logged;
        kept.documents += 1;
        continue;
      }
      if (seat?.row !== undefined) {
        const row = installation.roomed(place.table) ? await ctx.db.get(place.table, id) : null;
        const room = installation.room(place.table, place.rowId, row ?? undefined);
        holding.push({
          ...rest,
          place,
          id,
          ...(typeof room === "string" ? { room } : {}),
          value: seat.base,
          entries: seat.row.entries,
          rest: seat.row.rest,
          seated: { bytes: seat.row.bytes },
          present: true,
          restore: seat.base,
          left: seat.digest,
        });
        continue;
      }
      const key = `${place.table}\u0000${place.rowId}`;
      const row = read.has(key) ? (read.get(key) ?? null) : await ctx.db.get(place.table, id);
      read.set(key, row);
      if (row === null) {
        kept.bytes += rest.logged;
        kept.documents += 1;
        continue;
      }
      const value = valueOf(row, place.name, rest.kind);
      const seated = seat !== undefined && digest(value) === seat.digest;
      const room = installation.room(place.table, place.rowId, row);
      holding.push({
        ...rest,
        place,
        id,
        ...(typeof room === "string" ? { room } : {}),
        value: seated ? seat.base : value,
        entries: row.embedded,
        rest: Folds.rest(row, place.name),
        present: row[place.name] !== undefined,
        ...(seated ? { restore: seat.base, left: seat.digest } : {}),
      });
    }
    return { holding, read, kept };
  }

  /** One field as `chunks.hold` takes it. */
  static #asked(
    this: void,
    each: Held,
    framed: (each: { place: Place; present: boolean }) => Framed,
  ) {
    const {
      place,
      kind,
      own,
      stood,
      level,
      adoption,
      unstarted,
      named,
      read: judged,
      digest: seen,
      viewed,
      leaves,
      value,
      rest,
      entries,
      left,
      cuts,
    } = each;
    const entry = entryOf(entries === undefined ? null : { embedded: entries }, place.name);
    return {
      ...place,
      kind,
      value,
      digest: seen,
      ...(judged === value || seen === digest(value)
        ? {}
        : {
            read: judged,
            ...(viewed === undefined ? {} : { viewed }),
            ...(leaves === undefined || digest(value) === leaves ? {} : { moved: true as const }),
          }),
      rest,
      ...(entry === undefined ? {} : { entry }),
      own: [own],
      ...(stood === undefined ? {} : { stood }),
      ...(level === undefined ? {} : { level }),
      ...(adoption === undefined ? {} : { adoption }),
      ...(unstarted === undefined ? {} : { unstarted }),
      ...(named === undefined ? {} : { named }),
      ...(left === undefined ? {} : { left }),
      framed: framed(each),
      logged: each.logged,
      ...(cuts === undefined ? {} : { cuts }),
      ...(each.room === undefined ? {} : { room: each.room }),
    };
  }

  /** {@link Hold}: the trial of a hold of `fields`: `chunks.hold` thrown out whole with what it
   * found, before a record whose run renders their rows commits anything (fields/log.yaml,
   * Deferred); none where no field's row stands. A run's trial keeps of each field's own records
   * those of the records it commits (`cuts`, the hold's `through`). */
  static async trial(
    ctx: Mutation,
    installation: Pick<Installation, "roomed" | "room">,
    fields: readonly Holds[],
    writer: string,
  ): Promise<FunctionArgs<EmbeddedComponent["chunks"]["hold"]> | undefined> {
    const { holding, read, kept } = await Folds.#read(ctx, installation, fields, {
      bytes: 0,
      documents: 0,
    });
    if (holding.length === 0) return undefined;
    const framed = Folds.#frames(holding, read);
    return {
      trial: true,
      keep: kept,
      marks: { writer, rows: [], forget: [], verdicts: [] },
      fields: Paged.encode(holding.map((each) => Folds.#asked(each, framed))),
    };
  }

  /** {@link Hold}: the trial `args` made, and what it found ({@link Folds.tried}). */
  /** {@link Patch} */
  static async kept(
    this: void,
    ctx: Mutation,
    installation: Pick<Installation, "component">,
    field: string,
    version: Version,
    seed: string | undefined,
  ): Promise<Uint8Array[] | undefined> {
    const parts = await ctx.runQuery(installation.component.chunks.kept, {
      field,
      version,
      ...(seed === undefined ? {} : { seed }),
    });
    return parts?.map((part) => new Uint8Array(part));
  }

  static async try(
    ctx: Mutation,
    installation: Pick<Installation, "component">,
    args: FunctionArgs<EmbeddedComponent["chunks"]["hold"]>,
  ): Promise<{ held: boolean; refused?: Refused }> {
    return Folds.tried(
      await ctx.runMutation(installation.component.chunks.hold, args).then(
        () => undefined,
        (error: unknown) => error,
      ),
    );
  }

  /** {@link Hold}: the trial `args` made by a record's replay once its run wrote every column
   * it writes, thrown out of the replay as the hold threw it where it does not hold, so the replay
   * rolls back whole and its call reads what the trial found ({@link Trial.decode}). */
  static async ensure(
    ctx: Mutation,
    installation: Pick<Installation, "component">,
    args: FunctionArgs<EmbeddedComponent["chunks"]["hold"]>,
  ): Promise<void> {
    const thrown = await ctx.runMutation(installation.component.chunks.hold, args).then(
      () => undefined,
      (error: unknown) => error,
    );
    const { held } = Folds.tried(thrown);
    Transport.why("tried", 1, held ? "held" : "unheld");
    if (!held) throw thrown;
  }

  /** {@link Hold}: what a trial found, from what `chunks.hold` threw: every field held, or not,
   * and what it would refuse of the call's own records. */
  static tried(this: void, thrown: unknown): { held: boolean; refused?: Refused } {
    if (Folds.unread(thrown)) throw thrown;
    const tried = Trial.decode(thrown);
    if (tried === undefined)
      throw thrown instanceof Error
        ? thrown
        : hostedError("EMBEDDED_INVARIANT", "a held field's trial answered no trial");
    return tried;
  }

  /** {@link Hold}: `trial` as a call hands it to the run of `rows`: a field whose value the row
   * the run is handed holds already is named `handed`, its value crossing once, in that row. */
  static crossing(this: void, trial: HoldArgs, rows: readonly HandedRow[]): Handoff {
    const handed = Folds.#handed(rows);
    return {
      ...trial,
      fields: trial.fields.map((page) =>
        page.map(({ value, ...field }) => {
          const row = handed.get(`${field.table}\u0000${field.rowId}`);
          return row !== undefined &&
            row !== null &&
            digest(valueOf(row, field.name, ensureKind(field.kind))) === digest(value)
            ? { ...field, handed: true as const }
            : { ...field, value };
        }),
      ),
    };
  }

  /** {@link Hold}: the trial a run was handed beside `rows`, each `handed` field's value read
   * from its row there ({@link Folds.crossing}). */
  static crossed(this: void, trial: Handoff, rows: readonly HandedRow[]): HoldArgs {
    const handed = Folds.#handed(rows);
    return {
      ...trial,
      fields: trial.fields.map((page) =>
        page.map(({ handed: named, value, ...field }) => {
          if (named !== true) return { ...field, value };
          const row = handed.get(`${field.table}\u0000${field.rowId}`);
          if (row === undefined || row === null)
            throw hostedError("EMBEDDED_INVARIANT", "a trial named a row its run was not handed");
          return { ...field, value: valueOf(row, field.name, ensureKind(field.kind)) };
        }),
      ),
    };
  }

  /** {@link Hold}: `trial` over its rows as the run left them, every column a record of the
   * run wrote counted: each row's bytes beside its held fields ({@link Folds.#frames}) read again,
   * and each of its fields' `rest` and frame moved by what they grew, so a later record's plain
   * write that leaves a held field's row past a document's bytes fails the trial as it would the
   * hold at the call's end. A row the run deleted, or the trial read none of, stands as it was. */
  static async left(this: void, ctx: Mutation, trial: HoldArgs): Promise<HoldArgs> {
    const names = new Map<string, { table: string; rowId: string; names: Set<string> }>();
    for (const page of trial.fields)
      for (const { table, rowId, name } of page) {
        const key = `${table}\u0000${rowId}`;
        const row = names.get(key) ?? { table, rowId, names: new Set<string>() };
        row.names.add(name);
        names.set(key, row);
      }
    const bases = new Map<string, number>();
    for (const [key, { table, rowId, names: held }] of names) {
      const id = ctx.db.normalizeId(table, rowId);
      const row = id === null ? null : await ctx.db.get(table, id);
      if (row === null) continue;
      const framed: Record<string, unknown> = { ...row };
      const entries: Record<string, unknown> = { ...recordOf(row.embedded) };
      for (const name of held) {
        delete framed[name];
        delete entries[name];
      }
      bases.set(key, DocumentSize.value({ ...framed, embedded: entries }));
    }
    return {
      ...trial,
      fields: trial.fields.map((page) =>
        page.map((field) => {
          const base = bases.get(`${field.table}\u0000${field.rowId}`);
          const { framed } = field;
          if (base === undefined || framed === undefined || framed.base === 0) return field;
          const grown = base - framed.base;
          return grown === 0
            ? field
            : { ...field, rest: field.rest + grown, framed: { ...framed, base } };
        }),
      ),
    };
  }

  static #handed(
    this: void,
    rows: readonly HandedRow[],
  ): ReadonlyMap<string, GenericDocument | null> {
    return new Map(rows.map(({ table, rowId, row }) => [`${table}\u0000${rowId}`, row]));
  }

  /** {@link Replay}: how each of `holding`'s rows stands before the push patches it
   * ({@link Framed}), at its size as Convex measures it: a row the hold read from that document,
   * and a row a seat stands over, which the hold does not read, from the row as the run left it
   * ({@link Folds.rest}), the seats of one row standing on the one document their run left. Each
   * row's version entries are kept beside its fields' values, the `embedded` object counted
   * though the patch writes none into it. */
  static #frames(
    this: void,
    holding: readonly {
      place: Place;
      present: boolean;
      rest: number;
      entries: unknown;
      seated?: { bytes: number };
    }[],
    read: ReadonlyMap<string, GenericDocument | null>,
  ): (each: { place: Place; present: boolean }) => Framed {
    const names = new Map<string, Set<string>>();
    for (const { place } of holding) {
      const key = `${place.table}\u0000${place.rowId}`;
      names.set(key, (names.get(key) ?? new Set()).add(place.name));
    }
    const stored = new Map<string, number>();
    const bases = new Map<string, number>();
    for (const [key, held] of names) {
      const row = read.get(key);
      if (row === undefined || row === null) continue;
      const framed: Record<string, unknown> = { ...row };
      const entries: Record<string, unknown> = { ...recordOf(row.embedded) };
      for (const name of held) {
        const value: unknown = row[name];
        stored.set(
          `${key}\u0000${name}`,
          value === undefined ? 0 : Folds.#key(name) + DocumentSize.value(value),
        );
        delete framed[name];
        delete entries[name];
      }
      bases.set(key, DocumentSize.value({ ...framed, embedded: entries }));
    }
    for (const { place, rest, entries, seated } of holding) {
      const key = `${place.table}\u0000${place.rowId}`;
      if (seated === undefined || read.has(key)) continue;
      const at = `${key}\u0000${place.name}`;
      const entry: unknown = recordOf(entries)?.[place.name];
      const named = Folds.#key(place.name);
      const was =
        entries === undefined || entries === null
          ? Folds.#key("embedded") + DocumentSize.value({})
          : 0;
      const field =
        seated.bytes -
        rest +
        named +
        DocumentSize.value("") +
        was +
        (entry === undefined
          ? named + DocumentSize.value(ENTRY)
          : DocumentSize.value(ENTRY) - DocumentSize.value(entry));
      stored.set(at, field);
      const base = bases.get(key) ?? seated.bytes + was;
      bases.set(key, base - field - (entry === undefined ? 0 : named + DocumentSize.value(entry)));
    }
    return ({ place, present }) => {
      const key = `${place.table}\u0000${place.rowId}`;
      return {
        row: key,
        base: bases.get(key) ?? 0,
        stored: stored.get(`${key}\u0000${place.name}`) ?? 0,
        ...(present ? {} : { absent: true as const }),
      };
    };
  }

  static #key(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }
}
