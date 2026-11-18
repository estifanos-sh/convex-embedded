/**
 * The settle of a field held as chunks (hybrid H): a push's wake, or a fold's link, decides on a
 * stale read whether a live job will fold what it would, and otherwise folds the field in the
 * component, writing its value and version entry into the application row only when the fold moved
 * the value or found the entry other than the control's row version ({@link Versioned}). Each run is
 * one stale query and, unless it exits, one component mutation. The push's stale `check`
 * is here too, since it reads the row's value beside the component's `S` on one snapshot.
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
import type { Installation } from "./installation";
import { Transport } from "./transport";
import type { Exit, Holding, Snapshot, Wedged } from "../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";

type Mutation = GenericMutationCtx<GenericDataModel>;
type Query = GenericQueryCtx<GenericDataModel>;

const MODULE = `${Transport.MODULE}/_settle`;
/** This deployment's wedge pair: a fold that failed past one record wedges the field under it,
 * and a later deploy's contract retries it ({@link Wedged}). */
const CODE = { code: "fold", digest: CURRENT_WIRE_CONTRACT_ID };
/** A version entry as the fold writes one, by its size: a counter and 8 random bytes in hex. */
const ENTRY: Version = { counter: 0, nonce: "0".repeat(16) };

export const placeArgs = {
  field: v.string(),
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
};
export type Place = ObjectType<typeof placeArgs>;

const checkArgs = {
  writer: v.string(),
  whole: v.boolean(),
  fields: v.array(v.object({ ...placeArgs, ops: v.array(v.bytes()) })),
};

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
  static readonly CHECK = makeFunctionReference<"query", ObjectType<typeof checkArgs>, Checked>(
    `${MODULE}:checking`,
  );
  static readonly SETTLE = makeFunctionReference<"mutation", Place, null>(`${MODULE}:settle`);
  static readonly FURTHER = makeFunctionReference<
    "query",
    { field: string; incs: number[]; version: Version },
    Doc<"chunkBodies">[] | null
  >(`${MODULE}:further`);
  static readonly DECIDE = makeFunctionReference<
    "query",
    { field: string; job: string },
    { exit?: string; behind?: true }
  >(`${MODULE}:deciding`);

  /** The push's `S` for each field of its call, with each row's value and entry, on one snapshot
   * and in one component read ({@link Snapshot}). */
  readonly checking: RegisteredQuery<"internal", ObjectType<typeof checkArgs>, Promise<Checked>>;
  /** The chunks a push's correction needs past its check's, on its stale snapshot. */
  readonly further: RegisteredQuery<
    "internal",
    { field: string; incs: number[]; version: Version },
    Promise<Doc<"chunkBodies">[] | null>
  >;
  /** {@link Exit} */
  readonly deciding: RegisteredQuery<
    "internal",
    { field: string; job: string },
    Promise<{ exit?: string; behind?: true }>
  >;
  /** A wake or a link of a field: its stale decision, then its fold unless it exits. */
  readonly settle: RegisteredMutation<"internal", Place, Promise<null>>;

  constructor(installation: Pick<Installation, "component" | "kinds">) {
    const { component } = installation;
    const kindOf = ({ table, name }: { table: string; name: string }): Kind => {
      const kind = installation.kinds.get(table)?.get(name);
      if (kind === undefined) throw hostedError("EMBEDDED_INVARIANT", `${table}.${name} is held`);
      return kind;
    };
    this.checking = internalQueryGeneric({
      args: checkArgs,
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
        const why = Transport.flag("EMBEDDED_BENCH_WHY");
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
      args: { field: v.string(), incs: v.array(v.number()), version: versionValidator },
      handler: async (ctx: Query, args) => await ctx.runQuery(component.chunks.bodies, args),
    });
    this.deciding = internalQueryGeneric({
      args: { field: v.string(), job: v.string() },
      handler: async (ctx: Query, { field, job }) => {
        const read: Driving = await ctx.runQuery(component.chunks.driving, { field });
        const held = new Map<string, boolean>();
        for (const id of [job, read.control?.job, read.oldest?.wake])
          if (id !== undefined) held.set(id, await live(ctx, id));
        const decision = new Chain(CODE).decide(read, job, (id) => held.get(id) === true);
        if (decision.kind === "exit") return { exit: decision.why };
        return decision.kind === "behind" ? { behind: true } : {};
      },
    });
    this.settle = internalMutationGeneric({
      args: placeArgs,
      handler: async (ctx: Mutation, place) => {
        const job = (await ctx.meta.getRequestMetadata()).scheduledFunctionId;
        if (job === null) return null;
        const asking = { field: place.field, job };
        let decided = await ctx.runQuery(Folds.DECIDE, asking, { useStaleSnapshot: true });
        if (decided.behind === true) decided = await ctx.runQuery(Folds.DECIDE, asking);
        if (decided.exit !== undefined) return null;
        const id = ctx.db.normalizeId(place.table, place.rowId);
        const row = id === null ? null : await ctx.db.get(place.table, id);
        const entry = entryOf(row, place.name);
        const link = await ctx.scheduler.runAfter(0, Folds.SETTLE, place);
        const kind = kindOf(place);
        const asked = {
          ...place,
          kind,
          ...(row === null ? {} : { value: valueOf(row, place.name, kind) }),
          rest: Folds.#rest(row, place.name),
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
          `${place.table}.${place.name}`,
          answer.kind,
          answer.kind === "folded" && answer.shown ? "shown" : "unshown",
        );
        if (answer.kind === "folded" && answer.shown && id !== null && row !== null)
          await Folds.#shown(ctx, place, id, row, answer);
        else if (answer.kind === "idle" || (answer.kind === "collected" && !answer.more))
          await ctx.scheduler.cancel(link);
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

  static async #shown(
    ctx: Mutation,
    place: Place,
    id: GenericId<string>,
    row: GenericDocument,
    { value, version }: { value: Value; version: Version },
  ): Promise<void> {
    const entries: unknown = row.embedded;
    await ctx.db.patch(place.table, id, {
      [place.name]: value,
      embedded: {
        ...(typeof entries === "object" && entries !== null ? entries : {}),
        [place.name]: version,
      },
    });
  }

  /** {@link Holding}: a push that writes the rows of `fields` folds each in that write, its call's
   * logged row `own` after the slice. A fold that throws rolls all of them back, leaving each row
   * to the settle the call woke. */
  static async hold(
    ctx: Mutation,
    installation: Pick<Installation, "component">,
    fields: readonly { place: Place; kind: Kind; own: string }[],
  ): Promise<void> {
    const held = [];
    for (const { place, kind, own } of fields) {
      const id = ctx.db.normalizeId(place.table, place.rowId);
      const row = id === null ? null : await ctx.db.get(place.table, id);
      if (id !== null && row !== null) held.push({ place, kind, own, id, row });
    }
    if (held.length === 0) return;
    const answers = await ctx
      .runMutation(installation.component.chunks.hold, {
        fields: held.map(({ place, kind, own, row }) => {
          const entry = entryOf(row, place.name);
          return {
            ...place,
            kind,
            value: valueOf(row, place.name, kind),
            rest: Folds.#rest(row, place.name),
            ...(entry === undefined ? {} : { entry }),
            own: [own],
          };
        }),
      })
      .catch(() => {
        Transport.why("hold", "rolled");
        return [];
      });
    for (const [at, answer] of answers.entries()) {
      const holding = held[at];
      if (holding === undefined) break;
      const { place, id, row } = holding;
      Transport.why(
        "hold",
        `${place.table}.${place.name}`,
        answer.kind,
        answer.kind === "folded" && answer.shown ? "shown" : "unshown",
      );
      if (answer.kind === "folded" && answer.shown) await Folds.#shown(ctx, place, id, row, answer);
    }
  }

  /** One wake of `place`'s field, scheduled by the call that logged its row. */
  static async wake(ctx: Mutation, place: Place): Promise<string> {
    return await ctx.scheduler.runAfter(0, Folds.SETTLE, place);
  }
}
