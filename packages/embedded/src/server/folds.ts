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
import { type GenericId, type ObjectType, type Value, v } from "convex/values";

import type { Driving } from "../component/chunked/answer";
import { Chain } from "../component/chunked/chain";
import type { Snap } from "../component/chunked/snapshot";
import { type Version, digest, versionValidator } from "../component/chunked/version";
import type { Doc } from "../component/server";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { errorMessage, hostedError } from "../lib/error";
import { DocumentSize } from "../lib/size";
import { Schema } from "../sequence/schema";
import type { Kind } from "../sequence/schema";
import type { Landed } from "./batch";
import type { Installation } from "./installation";
import { Transport } from "./transport";
import type { Exit, Holding, Snapshot, Wedged, Woken } from "../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";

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
/** A version entry as the fold writes one, by its size: a counter and 8 random bytes in hex. */
const ENTRY: Version = { counter: 0, nonce: "0".repeat(16) };

export const placeArgs = () => ({
  field: v.string(),
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
});
export type Place = ObjectType<ReturnType<typeof placeArgs>>;

/** A settle's job: a row and the held fields of it the job folds, each its ref and its name. */
const rowArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  fields: v.array(v.object({ field: v.string(), name: v.string() })),
});
export type Wake = ObjectType<ReturnType<typeof rowArgs>>;

const checkArgs = () => ({
  writer: v.string(),
  whole: v.boolean(),
  fields: v.array(v.object({ ...placeArgs(), ops: v.array(v.bytes()) })),
});

export interface Checked {
  readonly fields: readonly {
    readonly value: Value;
    readonly entry?: Version;
    readonly snap: Snap;
  }[];
  readonly at: bigint;
  /** The state's stamp on the snapshot (`Stamp.version`). */
  readonly stamp: string;
}

/** A row's version entry for `name`, as the fold wrote it beside the field. */
export function entryOf(row: GenericDocument | null, name: string): Version | undefined {
  const entries: unknown = row?.embedded;
  if (typeof entries !== "object" || entries === null) return undefined;
  const entry: unknown = Reflect.get(entries, name);
  if (typeof entry !== "object" || entry === null) return undefined;
  const counter: unknown = Reflect.get(entry, "counter");
  const nonce: unknown = Reflect.get(entry, "nonce");
  return typeof counter === "number" && typeof nonce === "string" ? { counter, nonce } : undefined;
}

/** A row's value of a field of `kind`, a missing one its kind's empty value. */
export function valueOf(row: GenericDocument | null, name: string, kind: Kind): Value {
  const value: Value | undefined = row?.[name];
  return value ?? Schema.empty(kind) ?? null;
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

export class Folds {
  static readonly CHECK = makeFunctionReference<
    "query",
    ObjectType<ReturnType<typeof checkArgs>>,
    Checked
  >(`${MODULE}:checking`);
  static readonly SETTLE = makeFunctionReference<"mutation", Wake, null>(`${MODULE}:settle`);
  static readonly FURTHER = makeFunctionReference<
    "query",
    { field: string; incs: number[]; version: Version },
    Doc<"chunkBodies">[] | null
  >(`${MODULE}:further`);
  static readonly DECIDE = makeFunctionReference<
    "query",
    { fields: string[]; job: string },
    { exit?: string; behind?: true }[]
  >(`${MODULE}:deciding`);

  /** The push's `S` for each field of its call, with each row's value and entry, on one snapshot
   * and in one component read ({@link Snapshot}). */
  readonly checking: RegisteredQuery<
    "internal",
    ObjectType<ReturnType<typeof checkArgs>>,
    Promise<Checked>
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
  readonly settle: RegisteredMutation<"internal", Wake, Promise<null>>;

  constructor(installation: Pick<Installation, "component" | "kinds">) {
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
      handler: async (ctx: Query, { writer, whole, fields }) => {
        const rows: { value: Value; entry: Version | undefined }[] = [];
        const asked: { field: string; kind: Kind; digest: string; ops: ArrayBuffer[] }[] = [];
        for (const { field, table, rowId, name, ops } of fields) {
          const kind = kindOf({ table, name });
          const row = await rowOf(ctx, table, rowId);
          const value = valueOf(row, name, kind);
          rows.push({ value, entry: entryOf(row, name) });
          asked.push({ field, kind, digest: digest(value), ops });
        }
        const why = Transport.BENCH_WHY;
        const before = why ? await ctx.meta.getTransactionMetrics() : undefined;
        const { snaps, stamp }: { snaps: Snap[]; stamp: string } = await ctx.runQuery(
          component.chunks.view,
          {
            writer,
            whole,
            fields: asked,
          },
        );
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
          fields: rows.map(({ value, entry }, at) => ({
            value,
            ...(entry === undefined ? {} : { entry }),
            snap: snaps[at] ?? Folds.#unviewed(),
          })),
          at: ctx.meta.getSnapshotTs(),
          stamp,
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
    this.settle = internalMutationGeneric({
      get args() {
        return rowArgs();
      },
      handler: async (ctx: Mutation, { table, rowId, fields }) => {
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
        const id = ctx.db.normalizeId(table, rowId);
        const row = id === null ? null : await ctx.db.get(table, id);
        const link = await ctx.scheduler.runAfter(0, Folds.SETTLE, {
          table,
          rowId,
          fields: folding,
        });
        const patch: Record<string, Value> = {};
        const entries: unknown = row?.embedded;
        const versions: Record<string, Version> = {};
        let ended = true;
        for (const { field, name } of folding) {
          const place = { field, table, rowId, name };
          const entry = entryOf(row, name);
          const kind = kindOf(place);
          const asked = {
            ...place,
            kind,
            ...(row === null ? {} : { value: valueOf(row, name, kind) }),
            rest: Folds.#rest(row, name),
            ...(entry === undefined ? {} : { entry }),
          };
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
            patch[name] = answer.value;
            versions[name] = answer.version;
          }
          if (!(answer.kind === "idle" || (answer.kind === "collected" && !answer.more)))
            ended = false;
        }
        if (Object.keys(patch).length > 0 && id !== null && row !== null)
          await ctx.db.patch(table, id, {
            ...patch,
            embedded: {
              ...(typeof entries === "object" && entries !== null ? entries : {}),
              ...versions,
            },
          });
        if (ended) await ctx.scheduler.cancel(link);
        return null;
      },
    });
  }

  static #unviewed(this: void): never {
    throw hostedError("EMBEDDED_INVARIANT", "a call's view answered fewer fields");
  }

  /** The bytes of `row` beside its value of `name` once {@link Folds.#shown} writes it: every
   * other field, the field's key and its version entry, as Convex measures a document. */
  static #rest(this: void, row: GenericDocument | null, name: string): number {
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

  /** The row's field and its version entry patched over the row's `entries`; answers the entries
   * the row now holds, which a later patch of another field of the row starts from. */
  static async #shown(
    ctx: Mutation,
    place: Place,
    id: GenericId<string>,
    entries: unknown,
    { value, version }: { value: Value; version: Version },
  ): Promise<Record<string, unknown>> {
    const embedded = {
      ...(typeof entries === "object" && entries !== null ? entries : {}),
      [place.name]: version,
    };
    await ctx.db.patch(place.table, id, { [place.name]: value, embedded });
    return embedded;
  }

  /** {@link Holding}: a push that writes the rows of `fields` folds each in that write, its call's
   * logged row `own` after the slice. A fold that throws rolls all of them back, leaving each row
   * to the settle the call woke. Answers the chunks of each field it showed that `answer` asks. */
  static async hold(
    ctx: Mutation,
    installation: Pick<Installation, "component">,
    fields: readonly { place: Place; kind: Kind; own: string; answer?: Asked }[],
  ): Promise<Landed[]> {
    const held = [];
    for (const { place, kind, own, answer } of fields) {
      const id = ctx.db.normalizeId(place.table, place.rowId);
      const row = id === null ? null : await ctx.db.get(place.table, id);
      if (id !== null && row !== null) held.push({ place, kind, own, answer, id, row });
    }
    if (held.length === 0) return [];
    const entries = new Map<string, unknown>();
    const answers = await ctx
      .runMutation(installation.component.chunks.hold, {
        fields: held.map(({ place, kind, own, answer, row }) => {
          const entry = entryOf(row, place.name);
          return {
            ...place,
            kind,
            value: valueOf(row, place.name, kind),
            rest: Folds.#rest(row, place.name),
            ...(entry === undefined ? {} : { entry }),
            own: [own],
            ...(answer === undefined ? {} : { answer }),
          };
        }),
      })
      .catch(() => {
        Transport.why("hold", "rolled");
        return [];
      });
    const landed: Landed[] = [];
    for (const [at, { folded, chunks }] of answers.entries()) {
      const holding = held[at];
      if (holding === undefined) break;
      const { place, id, row } = holding;
      Transport.why(
        "hold",
        `${place.table}.${place.name}`,
        folded.kind,
        folded.kind === "folded" && folded.shown ? "shown" : "unshown",
      );
      if (folded.kind === "folded" && folded.shown)
        entries.set(
          id,
          await Folds.#shown(ctx, place, id, entries.get(id) ?? row.embedded, folded),
        );
      if (chunks !== undefined) landed.push({ field: place.field, chunks });
    }
    return landed;
  }

  /** One wake of a row's held fields, scheduled by the call that logged their rows ({@link Woken}). */
  static async wake(ctx: Mutation, wake: Wake): Promise<string> {
    return await ctx.scheduler.runAfter(0, Folds.SETTLE, wake);
  }
}
