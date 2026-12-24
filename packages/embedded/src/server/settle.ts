import { Rows as Keyed } from "../lib/rows";
import {
  type FunctionReference,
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
  v,
  type Value,
} from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { Meter } from "../component/meter";
import { type Cut, applyCuts } from "../component/sequenced/cut";
import { Lineage } from "../component/sequenced/lineage";
import { Rows } from "../component/sequenced/dropped";
import { Domain } from "../lib/domain";
import { EMBEDDED_SNAPSHOT_STALE, EmbeddedError, errorMessage, hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import type { Usage } from "../lib/limit";
import { EMBEDDED, Embedded, type Placement, type Unit } from "../schema/embedded";
import { fieldValue } from "../schema/field";
import { decodeValue } from "../runtime/context/values";
import { bounded } from "./capture";
import { Folds } from "./folds";
import { type Narrowed, narrowedValidator } from "../component/status";
import { HeldKind } from "./held";
import { pathReference } from "./hosted";
import { Installation } from "./installation";
import { Serialized } from "./serialized";
import { Settles } from "./settles";
import { Lineages } from "./lineage";
import { Principal } from "./principal";
import { Remint } from "./remint";
import type { ModuleOptions } from "./module";
import { Transport } from "./transport";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";
import type {
  Adopted,
  Collected,
  Control,
  Seeded,
  Settled,
  Shown,
  Slice,
  Snapshot,
  Wedged,
} from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Unlogged } from "../../../../docs/spec/fields/merge.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";
import type { Minted } from "../../../../docs/spec/sync/reset.md";
import type { Housed, Marked } from "../../../../docs/spec/sync/peers.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link Settled} */
const settleArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  rest: v.optional(v.array(v.object({ table: v.string(), rowId: v.string() }))),
  term: v.optional(v.number()),
  narrowed: v.optional(narrowedValidator()),
  failure: v.optional(v.string()),
  entered: v.optional(v.literal(true)),
});
const foldArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  term: v.optional(v.number()),
  narrowed: v.optional(narrowedValidator()),
  entered: v.optional(v.literal(true)),
});
const foldReturns = () =>
  v.union(
    v.object({ kind: v.literal("exit") }),
    v.object({ kind: v.literal("flipped"), flipped: v.boolean(), term: v.number() }),
    v.object({
      kind: v.literal("folded"),
      rows: v.number(),
      more: v.boolean(),
      term: v.number(),
      digests: v.array(v.object({ field: v.string(), digest: v.string() })),
      control: v.optional(v.string()),
    }),
  );
type Folded = Infer<ReturnType<typeof foldReturns>>;
const drivingArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  at: v.int64(),
  job: v.optional(v.string()),
  term: v.optional(v.number()),
  entered: v.optional(v.literal(true)),
  flip: v.optional(v.literal(true)),
});
type Verdict = {
  exit: boolean;
  term?: number;
  row?: GenericDocument;
};
type Ask = ObjectType<ReturnType<typeof drivingArgs>>;
type Asked = ObjectType<ReturnType<typeof foldArgs>>;
type SettleArgs = ObjectType<ReturnType<typeof settleArgs>>;

const MODULE = `${Transport.MODULE}/_settle`;
/** {@link Wedged} */
const HELD: Partial<Usage> = {
  ...Meter.FOLD,
  documentsWritten: Meter.STEP.documentsWritten,
  bytesWritten: Meter.STEP.bytesWritten,
};
/** {@link Settled}, {@link Wedged} */
const LIMIT = "EMBEDDED_INADMISSIBLE";
/** {@link Wedged} */
const WEDGE = CURRENT_WIRE_CONTRACT_ID;

/** {@link Settled}, {@link Control} */
export class Settle {
  readonly rows: Folds["rows"];

  /** {@link Stale}, {@link Snapshot}, {@link Collected} */
  static async stand(
    ctx: Ctx,
    rows: readonly { table: string; rowId: string }[],
  ): Promise<boolean[]> {
    if (rows.length === 0) return [];
    const { rows: read, at } = await Settles.read(
      ctx,
      rows.map(({ table, rowId }) => ({ table, id: rowId })),
      true,
    );
    const current = at === ctx.meta.getSnapshotTs();
    return rows.map((_, at) => !current || (read[at] !== null && read[at] !== undefined));
  }

  /** {@link Control} */
  readonly driving: RegisteredQuery<"internal", Ask, Promise<Verdict>>;

  /** {@link Adopted}, {@link Control} */
  readonly fold: RegisteredMutation<"internal", Asked, Promise<Folded>>;

  /** {@link Control}, {@link Wedged}, {@link Settled} */
  readonly run: RegisteredMutation<"internal", SettleArgs, Promise<null>>;

  readonly folds: Folds;

  /** {@link Minted} */
  readonly remint: RegisteredMutation<"internal", { slice: number }, Promise<null>>;

  /** {@link Nested} */
  readonly loads: RegisteredMutation<"internal", { target: string }, Promise<number>>;

  constructor({ component, analysis, contexts }: Omit<ModuleOptions, "manifest">) {
    const installation = new Installation({
      component,
      schema: new Serialized(analysis),
      contexts,
    });
    this.folds = new Folds();
    this.rows = this.folds.rows;
    this.remint = internalMutationGeneric({
      get args() {
        return { slice: v.number() };
      },
      get returns() {
        return v.null();
      },
      handler: async (ctx: Ctx, { slice }) => {
        await new Remint(ctx, installation).run(slice);
        return null;
      },
    });
    this.loads = internalMutationGeneric({
      get args() {
        return { target: v.string() };
      },
      get returns() {
        return v.number();
      },
      handler: async (ctx: Ctx, { target }) => {
        const used = async () => (await ctx.meta.getTransactionMetrics()).databaseQueries.used;
        const before = await used();
        const reference = target.startsWith("function://") ? target : pathReference(target);
        const schedule = (named: FunctionReference<"mutation">) =>
          ctx.scheduler.runAfter(0, named, {});
        await Reflect.apply(schedule, undefined, [reference]).catch(() => null);
        return (await used()) - before;
      },
    });
    this.driving = internalQueryGeneric({
      get args() {
        return drivingArgs();
      },
      handler: async (
        ctx: GenericQueryCtx<GenericDataModel>,
        { table, rowId, at, job: self, term, entered, flip },
      ): Promise<Verdict> => {
        const control = await ctx.runQuery(component.fields.driving, { table, rowId });
        if (control === null)
          return ctx.meta.getSnapshotTs() >= at ? { exit: true } : { exit: false, term: 0 };
        const { term: held, job, bound, stepping, next, wedge } = control;
        if (wedge === WEDGE) return { exit: true };
        const live = async (named: string | undefined): Promise<boolean> => {
          const id =
            named === undefined ? null : ctx.db.system.normalizeId("_scheduled_functions", named);
          const scheduled =
            id === null ? null : await ctx.db.system.get("_scheduled_functions", id);
          return scheduled?.state.kind === "pending" || scheduled?.state.kind === "inProgress";
        };
        const snapshot = ctx.meta.getSnapshotTs();
        const owns = job !== undefined && job === self;
        if (owns && bound !== undefined && snapshot >= bound) {
          if (!stepping && (next === undefined || next.ts > bound)) return { exit: true };
        } else if (!owns && snapshot >= at) {
          if (next === undefined && !stepping) return { exit: true };
          const covered = bound !== undefined && next !== undefined && next.ts <= bound;
          if ((stepping || covered) && (await live(job))) return { exit: true };
          if (next?.wake !== undefined && next.wake !== self && (await live(next.wake)))
            return { exit: true };
        }
        if (snapshot < at) return { exit: false, term: held };
        const judged = entered !== true && !(flip === true && term === held);
        const id = judged ? ctx.db.normalizeId(table, rowId) : null;
        const row = id === null ? null : await ctx.db.get(table, id);
        return { exit: false, term: held, ...(row === null ? {} : { row }) };
      },
    });
    this.fold = internalMutationGeneric({
      get args() {
        return foldArgs();
      },
      get returns() {
        return foldReturns();
      },
      handler: async (
        ctx: Ctx,
        { table, rowId, term: asked, narrowed, entered },
      ): Promise<Folded> => {
        const job = (await ctx.meta.getRequestMetadata()).scheduledFunctionId;
        if (job === null) throw hostedError("EMBEDDED_INVARIANT", "a settle runs only as a job");
        const view = await ctx.runQuery(
          makeFunctionReference<"query", Ask, Verdict>(`${MODULE}:driving`),
          {
            table,
            rowId,
            at: ctx.meta.getSnapshotTs(),
            job,
            ...(asked === undefined ? {} : { term: asked }),
            ...(entered === undefined ? {} : { entered }),
            ...(narrowed?.kind === "flip" ? { flip: true as const } : {}),
          },
          { useStaleSnapshot: true },
        );
        if (view.exit || view.term === undefined) return { kind: "exit" };
        const declared = installation.kinds.get(table);
        const fields = [...(declared ?? [])].flatMap(([name, kind]) =>
          HeldKind.decode(kind) === undefined ? [{ name, kind }] : [],
        );
        const id = ctx.db.normalizeId(table, rowId);
        if (narrowed?.kind === "flip" && asked !== undefined) {
          const control = await ctx.runQuery(component.fields.driving, { table, rowId });
          if (asked === control?.term) {
            const flipped = await ctx.runMutation(component.fields.flip, {
              table,
              rowId,
              fields,
              term: asked,
            });
            return { kind: "flipped", flipped, term: asked };
          }
        }
        const judged: GenericDocument | undefined = view.row;
        let row = id === null ? null : (judged ?? (await ctx.db.get(table, id)));
        if (id === null || row === null) {
          const { id: lineage } = await new Lineages(ctx, installation, ctx.db).row(
            table,
            rowId,
            undefined,
          );
          await ctx.runMutation(component.fields.collect, {
            rows: Rows.encode([
              {
                table,
                rowId,
                fields: [...new Set([rowId, lineage])].flatMap((each) =>
                  [...(declared?.keys() ?? [])].map((named) => Lineage.ref(table, each, named)),
                ),
              },
            ]),
          });
          return { kind: "folded", rows: 0, more: false, term: 0, digests: [] };
        }
        const lineages = new Lineages(ctx, installation, ctx.db);
        const held = fields.map((each) => {
          const value = fieldValue(row ?? {}, each.name);
          return { ...each, value, seen: hashValue(Domain.PLAIN, value ?? null) };
        });
        const folded = await ctx.runMutation(component.fields.fold, {
          table,
          rowId,
          ...Settle.#room(installation, table, rowId, row),
          ...Settle.#units(row),
          fields: held.map(({ name, kind, value, seen }) => ({
            name,
            kind,
            seen,
            held: {
              ...(value === undefined ? {} : { value }),
              heads: lineages.placed(table, name, value).ids,
            },
          })),
          job,
          ...(narrowed === undefined ? {} : { limit: Settle.#limit(narrowed) }),
        });
        for (const { cuts, named } of folded.fields) lineages.answered(cuts, named);
        if (
          judged !== undefined &&
          folded.fields.some(({ shows, adopted }) => shows === true || adopted === true)
        ) {
          row = await ctx.db.get(table, id);
          if (row === null)
            throw hostedError(EMBEDDED_SNAPSHOT_STALE, `${table} ${rowId} is gone since`);
          for (const { name, seen } of held.filter((each) =>
            folded.fields.some((opened) => opened.name === each.name),
          ))
            if (hashValue(Domain.PLAIN, fieldValue(row, name) ?? null) !== seen)
              throw hostedError(EMBEDDED_SNAPSHOT_STALE, `${table} ${rowId} moved since`);
        }
        const digests = await Settle.#render(
          ctx,
          lineages,
          table,
          id,
          row,
          folded.fields.flatMap(({ field, name, cuts }) => {
            const read = held.find((each) => each.name === name);
            return cuts.length === 0 || read === undefined
              ? []
              : [{ field, name, value: read.value, seen: read.seen, cuts }];
          }),
          Settle.#placed(row, folded.units),
          folded.rows,
        );
        return {
          kind: "folded",
          rows: folded.rows,
          more: folded.more,
          term: folded.term,
          digests,
          ...(folded.control === undefined ? {} : { control: folded.control }),
        };
      },
    });
    this.run = internalMutationGeneric({
      get args() {
        return settleArgs();
      },
      get returns() {
        return v.null();
      },
      handler: async (ctx: Ctx, { table, rowId, rest, term, narrowed, failure, entered }) => {
        if (rest !== undefined && rest.length > 0) {
          await new Settles(ctx.scheduler).hand([{ table, rowId }, ...rest]);
          return null;
        }
        const again = async (
          next: Narrowed | undefined,
          at: number,
          failed?: string,
          digests: { field: string; digest: string }[] = [],
          enter?: true,
          control?: string,
        ): Promise<void> => {
          const job = await ctx.scheduler.runAfter(
            0,
            makeFunctionReference<"mutation", SettleArgs>(`${MODULE}:run`),
            {
              table,
              rowId,
              term: at,
              ...(next === undefined ? {} : { narrowed: next }),
              ...(failed === undefined ? {} : { failure: failed }),
              ...(enter === undefined ? {} : { entered: enter }),
            },
          );
          await ctx.runMutation(component.fields.hand, {
            table,
            rowId,
            term: at,
            job,
            digests,
            ...(next === undefined ? {} : { narrowed: next }),
            ...(control === undefined ? {} : { control }),
          });
        };
        let folded: Folded;
        try {
          const fold = makeFunctionReference<"mutation", Asked, Folded>(`${MODULE}:fold`);
          const limits = await new Meter(ctx).within(HELD, HELD);
          if (typeof limits === "string") throw hostedError("EMBEDDED_INVARIANT", limits);
          folded = await ctx.runMutation(
            fold,
            {
              table,
              rowId,
              ...(term === undefined ? {} : { term }),
              ...(narrowed === undefined ? {} : { narrowed }),
              ...(entered === undefined ? {} : { entered }),
            },
            { transactionLimits: limits },
          );
          if (folded.kind === "flipped" && !folded.flipped)
            throw hostedError("EMBEDDED_INVARIANT", failure ?? "a row no fold passes");
        } catch (error) {
          const control = await ctx.runQuery(component.fields.driving, { table, rowId });
          if (Settle.#code(error) === EMBEDDED_SNAPSHOT_STALE) {
            await again(narrowed, control?.term ?? 0, undefined, [], true, control?.control);
            return null;
          }
          const flipping =
            narrowed?.kind === "flip" && term !== undefined && term === control?.term;
          const faulted = !flipping && (await Settle.#faulted(ctx, error));
          if (faulted) {
            await again(
              Settle.#narrower(narrowed, Settle.#rows(error)),
              control?.term ?? 0,
              errorMessage(error),
              [],
              undefined,
              control?.control,
            );
            return null;
          }
          await ctx.runMutation(component.fields.wedge, {
            table,
            rowId,
            message: errorMessage(error),
            digest: WEDGE,
          });
          return null;
        }
        if (folded.kind === "exit") return null;
        if (folded.kind === "flipped") {
          await again({ kind: "rows", limit: 1 }, folded.term);
          return null;
        }
        if (folded.more)
          await again(
            Settle.#wider(narrowed, folded.rows),
            folded.term,
            undefined,
            folded.digests,
            undefined,
            folded.control,
          );
        return null;
      },
    });
  }

  /** {@link Settled}, {@link Wedged} */
  static async #faulted(this: void, ctx: Ctx, error: unknown): Promise<boolean> {
    if (Meter.timed(error) || (await new Meter(ctx).refuse(error)) !== undefined) return true;
    const code = Settle.#code(error);
    return code === "EMBEDDED_INVALID_ARGUMENT" || code === "EMBEDDED_INADMISSIBLE";
  }

  /** {@link Slice} */
  static #limit(this: void, narrowed: Narrowed): number {
    return narrowed.kind === "flip" ? 1 : narrowed.limit;
  }

  /** {@link Slice}, {@link Settled} */
  static #narrower(
    this: void,
    narrowed: Narrowed | undefined,
    tried: number | undefined,
  ): Narrowed {
    const took = [
      ...(narrowed === undefined ? [] : [Settle.#limit(narrowed)]),
      ...(tried === undefined ? [] : [tried]),
    ];
    if (took.length === 0) return { kind: "rows", limit: 1 };
    const limit = Math.floor(Math.min(...took) / 2);
    return limit === 0 ? { kind: "flip" } : { kind: "rows", limit };
  }

  /** {@link Slice} */
  static #wider(this: void, narrowed: Narrowed | undefined, rows: number): Narrowed | undefined {
    if (narrowed === undefined) return undefined;
    const limit = Settle.#limit(narrowed);
    if (rows === 0) return { kind: "rows", limit };
    return rows < limit ? undefined : { kind: "rows", limit: limit * 2 };
  }

  /** {@link Settled} */
  static #rows(this: void, error: unknown): number | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data: unknown = error.data;
    if (typeof data !== "object" || data === null) return undefined;
    const rows: unknown = Reflect.get(data, "rows");
    return typeof rows === "number" ? rows : undefined;
  }

  /** {@link Wedged} */
  static #written(this: void, error: unknown, rows: number, judged: boolean): unknown {
    const typed = error instanceof EmbeddedError || error instanceof ConvexError;
    const code = error instanceof EmbeddedError ? error.data.code : Settle.#code(error);
    const refused = typed
      ? code === LIMIT || code === "EMBEDDED_INVALID_ARGUMENT"
      : judged && error instanceof Error;
    return refused ? new ConvexError({ code: LIMIT, rows }) : error;
  }

  /** {@link Marked} */
  static #room(
    this: void,
    installation: Installation,
    table: string,
    rowId: string,
    row: GenericDocument | null,
  ): { room?: string } {
    const room = installation.room(table, rowId, row ?? undefined);
    return typeof room === "string" ? { room } : {};
  }

  /** {@link Housed} */
  static #units(this: void, row: GenericDocument): { units?: Unit[]; placed?: ArrayBuffer } {
    const { units, room } = Embedded.decode(row);
    return {
      ...(units.length === 0 ? {} : { units: [...units] }),
      ...(room === undefined ? {} : { placed: room }),
    };
  }

  /** {@link Ranked} */
  static #placed(
    this: void,
    row: GenericDocument,
    units: readonly Placement[],
  ): Record<string, Value> {
    if (units.length === 0) return {};
    return { [EMBEDDED]: decodeValue(Embedded.decode(row).placing(units).value) ?? {} };
  }

  static #code(this: void, error: unknown): unknown {
    if (!(error instanceof ConvexError)) return undefined;
    return typeof error.data === "object" && error.data !== null
      ? Reflect.get(error.data, "code")
      : undefined;
  }

  /** {@link Seeded}, {@link Capability}, {@link Unlogged} */
  static async seed(
    this: void,
    ctx: Ctx,
    installation: Installation,
    fields: readonly {
      table: string;
      rowId: string;
      field: string;
      digest: string;
      cap?: string | undefined;
      upTo?: bigint | undefined;
    }[],
  ): Promise<{ field: string; cap: string; upTo: bigint }[]> {
    const lineages = new Lineages(ctx, installation, ctx.db);
    const declared = fields.filter(({ table, field }) => {
      const kind = installation.kinds.get(table)?.get(field);
      const held = HeldKind.decode(kind) !== undefined;
      Transport.why("open", `${table}.${field}`, kind?.kind ?? "none", held ? "held" : "logged");
      return kind !== undefined && !held;
    });
    const identity = (await Principal.open(ctx))?.key;
    const writes = [];
    for (const { table, rowId, field, digest, cap, upTo } of declared) {
      const kind = installation.kinds.get(table)?.get(field);
      if (kind === undefined) continue;
      const id = ctx.db.normalizeId(table, rowId);
      const row = id === null ? null : await ctx.db.get(table, id);
      const held = row === null ? undefined : fieldValue(row, field);
      const ref = Lineage.ref(table, rowId, field);
      const renders = hashValue(Domain.PLAIN, held ?? null);
      const heads = lineages.placed(table, field, held).ids;
      writes.push({
        field: ref,
        owner: { table, rowId, name: field },
        ...(cap === undefined ? {} : { cap }),
        ...(upTo === undefined ? {} : { upTo }),
        named: digest,
        ...(row === null || (digest !== renders && heads.length === 0)
          ? {}
          : {
              proof: {
                kind,
                ...(held === undefined ? {} : { value: held }),
                heads,
                digest: renders,
              },
            }),
      });
    }
    const answers = await ctx.runMutation(installation.component.fields.seed, {
      ...(identity === undefined ? {} : { identity }),
      writes,
    });
    const out = [];
    const woken = new Keyed<true>();
    for (const { seeded, ...grant } of answers) {
      const owner = writes.find(({ field }) => field === grant.field)?.owner;
      if (seeded && owner !== undefined && !woken.has(owner.table, owner.rowId)) {
        woken.set(owner.table, owner.rowId, true);
        await new Settles(ctx.scheduler).logged(owner.table, owner.rowId);
      }
      out.push(grant);
    }
    return out;
  }

  /** {@link Settled}, {@link Shown}, {@link Control}, {@link Wedged} */
  static async #render(
    this: void,
    ctx: Ctx,
    lineages: Lineages,
    table: string,
    id: GenericId<string>,
    row: GenericDocument,
    fields: readonly {
      field: string;
      name: string;
      value: Value | undefined;
      seen: string;
      cuts: readonly Cut[];
    }[],
    shown: Readonly<Record<string, Value>>,
    rows: number,
  ): Promise<{ field: string; digest: string }[]> {
    const digests: { field: string; digest: string }[] = [];
    const patch: Record<string, Value | undefined> = { ...shown };
    const patched: GenericDocument = { ...row, ...shown };
    for (const { field, name, value: held, seen, cuts } of fields) {
      const moved = applyCuts(held, cuts);
      const value = moved === undefined ? undefined : await lineages.hosted(table, name, moved);
      const digest = hashValue(Domain.PLAIN, value ?? null);
      if (digest === seen) continue;
      digests.push({ field, digest });
      patch[name] = value;
      if (value === undefined) delete patched[name];
      else patched[name] = value;
    }
    const holds = Object.keys(shown).length > 0;
    if (digests.length === 0 && !holds) return digests;
    try {
      bounded(patched, id.length);
    } catch (error) {
      throw holds ? Settle.#written(error, rows, false) : error;
    }
    await ctx.db.patch(table, id, patch).catch((error: unknown) => {
      throw holds ? Settle.#written(error, rows, true) : error;
    });
    return digests;
  }
}
