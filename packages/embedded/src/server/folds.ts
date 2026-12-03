/**
 * The settle of a row's fields held as chunks (hybrid H): a push's wake, or a fold's link, decides
 * for each field on a stale read whether a live job will fold what it would, and otherwise folds
 * the field in the component, writing the values and version entries into the application row once,
 * each only when its fold moved the value or found the entry other than the control's row version
 * ({@link Versioned}, {@link Woken}). Each run is one stale query and, for each field that does not
 * exit, one component mutation. The push's stale `check` is here too, since it reads the row's
 * value beside the component's `S` on one snapshot.
 */
import {
  type FunctionArgs,
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
  type GenericQueryCtx,
  internalMutationGeneric,
  internalQueryGeneric,
  makeFunctionReference,
  type RegisteredMutation,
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

import type { Logging as Adoption } from "../component/chunked/adoptions";
import type { Driving } from "../component/chunked/answer";
import type { Owned } from "../component/chunked/fold";
import { Chain } from "../component/chunked/chain";
import { type Framed, Patched } from "../component/chunked/patched";
import type { Snap } from "../component/chunked/snapshot";
import { type Version, digest, versionValidator } from "../component/chunked/version";
import type { Doc } from "../component/server";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { errorMessage, hostedError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { record as recordOf } from "../lib/record";
import type { Usage } from "../lib/limit";
import { Loads } from "../component/loads";
import { Meter } from "../component/meter";
import { type Kind, Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import type { Landed } from "./batch";
import type { EmbeddedComponent } from "./define";
import type { Installation } from "./installation";
import { entryOf, Settles, shows, valueOf } from "./settles";
import type { Seated as SeatedLaw } from "../../../../docs/spec/mutations/nested.yaml";
import { Transport } from "./transport";
import { Paged, pagedValidator } from "./paged";
import type {
  Born,
  Exit,
  Holding,
  Snapshot,
  Wedged,
  Woken,
} from "../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";
import type { Replay, Room, Viewed } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Stale, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";

type Mutation = GenericMutationCtx<GenericDataModel>;

/** What a push asks of a field it folds: its chunks since the call's version, as its writer, with
 * the indexes of the placed authors' writers it names, under the capability its record
 * carried. */
export interface Asked {
  readonly version?: Version;
  readonly writer: string;
  readonly members: string[];
  readonly identity?: string;
  readonly upTo?: bigint;
  readonly cap?: string;
}
type Query = GenericQueryCtx<GenericDataModel>;

const MODULE = `${Transport.MODULE}/_settle`;
/** This deployment's wedge pair: a fold that failed past one record wedges the field under it,
 * and a later deploy's contract retries it ({@link Wedged}). */
const CODE = { code: "fold", digest: CURRENT_WIRE_CONTRACT_ID };
/** What a settle holds back for each field it narrows once its folds' call threw ({@link Wedged}). */
const HELD: Partial<Usage> = {
  ...Meter.FOLD,
  documentsWritten: Meter.STEP.documentsWritten,
  bytesWritten: Meter.STEP.bytesWritten,
};
/** A version entry as the fold writes one, by its size: a counter and 8 random bytes in hex. */
const ENTRY: Version = { counter: 0, nonce: "0".repeat(16) };

export const placeArgs = () => ({
  field: v.string(),
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
});
export type Place = ObjectType<ReturnType<typeof placeArgs>>;

/** What a settle asks the component's fold, or narrowing, of a field of a row it read. */
interface Fold extends Place {
  readonly kind: Kind;
  readonly value?: Value;
  readonly rest: number;
  readonly entry?: Version;
}

const wakeArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  fields: v.array(v.object({ field: v.string(), name: v.string() })),
});
/** A row and the held fields of it a settle folds, each its ref and its name. */
export type Wake = ObjectType<ReturnType<typeof wakeArgs>>;

/** A settle's job: its row, and the rows of the same wake past it, which it hands on in place of
 * settling any ({@link Woken}). */
const rowArgs = () => ({
  ...wakeArgs(),
  rest: v.optional(v.array(v.object(wakeArgs()))),
  /** The settle's own call of its folds, under the link it scheduled ({@link Wedged}). */
  link: v.optional(v.string()),
});
export type Job = ObjectType<ReturnType<typeof rowArgs>>;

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
interface Asking {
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

async function live(ctx: Query, named: string | undefined): Promise<boolean> {
  const id = named === undefined ? null : ctx.db.system.normalizeId("_scheduled_functions", named);
  const scheduled = id === null ? null : await ctx.db.system.get("_scheduled_functions", id);
  return scheduled?.state.kind === "pending" || scheduled?.state.kind === "inProgress";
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
type Crossing = Omit<Checked, "fields"> & {
  readonly fields: (Partial<Stored> & { readonly snap: Snap })[][];
};

export class Folds {
  static readonly CHECK = makeFunctionReference<
    "query",
    ObjectType<ReturnType<typeof checkArgs>>,
    Crossing
  >(`${MODULE}:checking`);
  static readonly FURTHER = makeFunctionReference<
    "query",
    { field: string; incs: number[]; version: Version },
    Doc<"chunkBodies">[] | null
  >(`${MODULE}:further`);
  static readonly SETTLE = makeFunctionReference<"mutation", Job, boolean | null>(
    `${MODULE}:settle`,
  );
  static readonly DECIDE = makeFunctionReference<
    "query",
    { fields: string[]; job: string },
    { exit?: string; behind?: true }[]
  >(`${MODULE}:deciding`);

  /** The push's `S` for each field of its call, with each row's value and entry, on one snapshot
   * and in one component read ({@link Snapshot}): of the fields first asked, those its meter holds,
   * each row read leaving the view a range for every field asked ({@link Uncharged}). */
  readonly checking: RegisteredQuery<
    "internal",
    ObjectType<ReturnType<typeof checkArgs>>,
    Promise<Crossing>
  >;
  /** The chunks a push's correction needs past its check's, on its stale snapshot. */
  readonly further: RegisteredQuery<
    "internal",
    { field: string; incs: number[]; version: Version },
    Promise<Doc<"chunkBodies">[] | null>
  >;
  /** {@link Exit}, for each field a job names. */
  readonly deciding: RegisteredQuery<
    "internal",
    { fields: string[]; job: string },
    Promise<{ exit?: string; behind?: true }[]>
  >;
  /** A wake or a link of a row's held fields: each one's stale decision, then the fold of each
   * that does not exit, and the row written once ({@link Woken}). */
  readonly settle: RegisteredMutation<"internal", Job, Promise<boolean | null>>;
  /** {@link Stale}: the rows a record named, in one read ({@link Room}); under `standing`, only
   * each row's `_id`, for a caller that asks only whether it stands. */
  readonly rows: RegisteredQuery<
    "internal",
    { rows: { table: string; id: string }[]; standing?: true },
    Promise<{ rows: (GenericDocument | null)[]; at: bigint }>
  >;

  constructor(installation: Pick<Installation, "component" | "kinds" | "loads">) {
    const { component } = installation;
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
        const room =
          (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining -
          LIMITS.callIndexRanges;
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
    this.deciding = internalQueryGeneric({
      get args() {
        return { fields: v.array(v.string()), job: v.string() };
      },
      handler: async (ctx: Query, { fields, job }) => {
        const held = new Map<string, boolean>();
        const out: { exit?: string; behind?: true }[] = [];
        for (const field of fields) {
          const read: Driving = await ctx.runQuery(component.chunks.driving, { field });
          for (const id of [job, read.control?.job, read.oldest?.wake])
            if (id !== undefined && !held.has(id)) held.set(id, await live(ctx, id));
          const decision = new Chain(CODE).decide(read, job, (id) => held.get(id) === true);
          if (decision.kind === "exit") out.push({ exit: decision.why });
          else out.push(decision.kind === "behind" ? { behind: true } : {});
        }
        return out;
      },
    });
    const asking = (row: GenericDocument | null, place: Place): Fold => {
      const kind = kindOf(place);
      const entry = entryOf(row, place.name);
      return {
        ...place,
        kind,
        ...(row === null ? {} : { value: valueOf(row, place.name, kind) }),
        rest: Folds.rest(row, place.name),
        ...(entry === undefined ? {} : { entry }),
      };
    };
    this.settle = internalMutationGeneric({
      get args() {
        return rowArgs();
      },
      handler: async (ctx: Mutation, { table, rowId, fields, rest = [], link }) => {
        if (link !== undefined)
          return await Folds.#fold(ctx, component, asking, link, table, rowId, fields);
        if (rest.length > 0) {
          await new Settles(ctx.scheduler).hand([{ table, rowId, fields }, ...rest]);
          return null;
        }
        const job = (await ctx.meta.getRequestMetadata()).scheduledFunctionId;
        if (job === null) return null;
        const refs = fields.map(({ field }) => field);
        const stale = await ctx.runQuery(
          Folds.DECIDE,
          { fields: refs, job },
          { useStaleSnapshot: true },
        );
        const behind = refs.filter((_, at) => stale[at]?.behind === true);
        const again =
          behind.length === 0 ? [] : await ctx.runQuery(Folds.DECIDE, { fields: behind, job });
        const folding = fields.filter((_, at) => {
          const decided =
            stale[at]?.behind === true ? again[behind.indexOf(refs[at] ?? "")] : stale[at];
          return decided !== undefined && decided.exit === undefined;
        });
        if (folding.length === 0) return null;
        const next = await new Settles(ctx.scheduler).row({ table, rowId, fields: folding });
        const reserve = folding.reduce<Partial<Usage>>((held) => Meter.plus(held, HELD), {});
        const ended = await ctx
          .runMutation(
            Folds.SETTLE,
            { table, rowId, fields: folding, link: next },
            {
              transactionLimits: await new Meter(ctx).handed(
                Folds.SETTLE,
                installation.loads,
                reserve,
              ),
            },
          )
          .catch(async (error: unknown) => {
            const row = await rowOf(ctx, table, rowId);
            for (const { field, name } of folding) {
              Transport.why("fold", `${table}.${name}`, "failed", errorMessage(error));
              await ctx.runMutation(component.chunks.narrow, {
                ...asking(row, { field, table, rowId, name }),
                ...CODE,
              });
            }
            return false;
          });
        if (ended === true) await ctx.scheduler.cancel(next);
        return null;
      },
    });
  }

  /**
   * {@link Wedged}: a settle's folds of `folding` and its one write of their row, in a call of
   * their own, so a throw there (the row's write refused, a fold's narrowing failing) rolls them
   * back and the settle narrows each field instead, keeping its link: every settle ends in a fold,
   * a flip or a wedge, each of which a reset waiting on the field wakes on (sync/reset.md,
   * Folded). Answers whether every field ended, so the link is not needed.
   */
  static async #fold(
    this: void,
    ctx: Mutation,
    component: Installation["component"],
    asking: (row: GenericDocument | null, place: Place) => Fold,
    link: string,
    table: string,
    rowId: string,
    folding: readonly { field: string; name: string }[],
  ): Promise<boolean> {
    const id = ctx.db.normalizeId(table, rowId);
    const row = id === null ? null : await ctx.db.get(table, id);
    const patch: Record<string, Value> = {};
    const entries: unknown = row?.embedded;
    const versions: Record<string, Version> = {};
    let ended = true;
    for (const { field, name } of folding) {
      const asked = asking(row, { field, table, rowId, name });
      const answer = await ctx
        .runMutation(component.chunks.fold, { ...asked, job: link })
        .catch(async (error: unknown) => {
          await ctx.runMutation(component.chunks.narrow, { ...asked, ...CODE });
          return { kind: "failed" as const, why: errorMessage(error) };
        });
      Transport.why(
        "fold",
        `${table}.${name}`,
        answer.kind,
        answer.kind === "folded" && answer.shown ? "shown" : "unshown",
      );
      if (answer.kind === "folded" && answer.shown) {
        if (shows(row, name, asked.kind, answer.value)) patch[name] = answer.value;
        versions[name] = answer.version;
      }
      if (!(answer.kind === "idle" || (answer.kind === "collected" && !answer.more))) ended = false;
    }
    if (Object.keys(versions).length > 0 && id !== null && row !== null)
      await ctx.db.patch(table, id, {
        ...patch,
        embedded: {
          ...(typeof entries === "object" && entries !== null ? entries : {}),
          ...versions,
        },
      });
    return ended;
  }

  /** {@link Viewed}: the most a field's check reads in the transaction with the load of the call
   * that reads it: of a started field its stale snapshot left behind, its row, control, adoptions,
   * the writer's dictionary entry and unfolded rows, and a map's entries
   * (`component/chunked/check.ts`). */
  static readonly #FIELD: Partial<Usage> = {
    databaseQueries: LIMITS.callIndexRanges + 6,
    documentsRead: LIMITS.heldFieldDocumentsRead,
    bytesRead: LIMITS.heldFieldBytesRead,
  };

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
    asking: Asking,
    stale?: boolean,
    rows?: readonly (Stored | undefined)[],
  ): Promise<Checked>;
  static check(
    this: void,
    ctx: Pick<Mutation, "runQuery" | "meta">,
    asking: Asking,
    stale: boolean,
    rows: readonly (Stored | undefined)[] | undefined,
    reserve: Partial<Usage>,
    loads: Loads,
  ): Promise<Checked | undefined>;
  static async check(
    this: void,
    ctx: Pick<Mutation, "runQuery" | "meta">,
    asking: Asking,
    stale = false,
    rows?: readonly (Stored | undefined)[],
    reserve?: Partial<Usage>,
    loads: Loads = Loads.NONE,
  ): Promise<Checked | undefined> {
    const meter = new Meter(ctx);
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
              transactionLimits: await meter.handed(Folds.CHECK, loads, reserve),
            }));
      return { ...checked, fields: Paged.decode(fields) };
    };
    const room = async (): Promise<boolean> =>
      reserve === undefined ||
      Meter.short(await meter.metrics(), Meter.plus(reserve, Folds.#FIELD)) === undefined;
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
   * unanswered is the one the row holds ({@link Holding}). */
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

  /** {@link Holding}: a push that writes the rows of `fields` folds each in that write, its call's
   * own row `own` after the slice, which it then never logs. A fold that throws rolls all of them
   * back, leaving every row to the log and the settle the call wakes. Answers the chunks of each
   * field it showed that `answer` asks, and the fields whose own rows it folded. A field of a row a
   * record of the call inserted never reaches it: it is bare ({@link Born}). Each folds on `read`,
   * the value the call's check judged its records on, never on what the call's own runs left in
   * the row since ({@link Holding}). Each row is patched once, whatever fields of it the hold
   * shows, since Convex counts every patch's write at the row's whole size (convex-backend
   * `database/src/writes.rs` `Writes::update`), a seat's restore too, though it writes back what
   * the row held before the run: a hold that rolled back measures its restores and the log of
   * every field before it writes them, refusing the call typed where they would not fit
   * ({@link Replay}). */
  static async hold(
    ctx: Mutation,
    installation: Pick<Installation, "component">,
    fields: readonly {
      place: Place;
      kind: Kind;
      own: Owned;
      stood?: number;
      level?: number;
      adoption?: Adoption;
      unstarted?: true;
      named?: { writer: string; index: number; version: Version };
      read: Value;
      answer?: Asked;
      seat?: Seated;
      logged: number;
    }[],
    marks: FunctionArgs<EmbeddedComponent["chunks"]["hold"]>["marks"],
    keep: { bytes: number; documents: number },
  ): Promise<{ landed: Landed[]; held: ReadonlySet<string>; marked: boolean }> {
    const out = { landed: new Array<Landed>(), held: new Set<string>(), marked: false };
    const holding = [];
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
        holding.push({
          ...rest,
          place,
          id,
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
      holding.push({
        ...rest,
        place,
        id,
        value: seated ? seat.base : value,
        entries: row.embedded,
        rest: Folds.rest(row, place.name),
        present: row[place.name] !== undefined,
        ...(seated ? { restore: seat.base, left: seat.digest } : {}),
      });
    }
    if (holding.length === 0) return out;
    const framed = Folds.#frames(holding, read);
    const answers = await ctx
      .runMutation(installation.component.chunks.hold, {
        keep: kept,
        marks,
        fields: Paged.encode(
          holding.map((each) => {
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
              answer,
              value,
              rest,
              entries,
              left,
            } = each;
            const entry = entryOf(entries === undefined ? null : { embedded: entries }, place.name);
            return {
              ...place,
              kind,
              value,
              ...(judged === value || digest(judged) === digest(value) ? {} : { read: judged }),
              rest,
              ...(entry === undefined ? {} : { entry }),
              own: [own],
              ...(stood === undefined ? {} : { stood }),
              ...(level === undefined ? {} : { level }),
              ...(adoption === undefined ? {} : { adoption }),
              ...(unstarted === undefined ? {} : { unstarted }),
              ...(named === undefined ? {} : { named }),
              ...(answer === undefined ? {} : { answer }),
              ...(left === undefined ? {} : { left }),
              framed: framed(each),
              logged: each.logged,
            };
          }),
        ),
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
      if (answered?.chunks !== undefined)
        out.landed.push({ field: place.field, chunks: answered.chunks });
    }
    for (const [id, { table, patch }] of patches) await ctx.db.patch(table, id, patch);
    return out;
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
