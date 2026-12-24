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
import { sameVersion, type Version } from "../component/chunked/version";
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
import type { Logs } from "../component/sequenced/lines";
import { HeldKind } from "./held";
import { pathReference } from "./hosted";
import { entryOf, shows, valueOf } from "./settles";
import type { Kind } from "../sequence/schema";
import { equalValues } from "../sequence/values";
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
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";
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
  limit: v.optional(v.number()),
  failure: v.optional(v.string()),
  code: v.optional(v.string()),
  entered: v.optional(v.literal(true)),
});
const foldArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  term: v.optional(v.number()),
  limit: v.optional(v.number()),
  code: v.optional(v.string()),
  entered: v.optional(v.literal(true)),
});
const foldReturns = () =>
  v.union(
    v.object({ kind: v.literal("exit") }),
    v.object({ kind: v.literal("flipped"), flipped: v.boolean(), term: v.number() }),
    v.object({
      kind: v.literal("folded"),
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
/** {@link Settled} */
const NARROWED = 1024;
const FLIP = 0;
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
        const control = await ctx.runQuery(component.fields.driving, {
          table,
          rowId,
          logs: Settle.#logs(installation, table),
        });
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
        const judged =
          entered !== true && !(flip === true && term === held) && next?.held === undefined;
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
        { table, rowId, term: asked, limit, code, entered },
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
            ...(limit === FLIP ? { flip: true as const } : {}),
          },
          { useStaleSnapshot: true },
        );
        if (view.exit || view.term === undefined) return { kind: "exit" };
        const declared = installation.kinds.get(table);
        const fields = [...(declared ?? [])].flatMap(([name, kind]) =>
          HeldKind.decode(kind) === undefined ? [{ name, kind }] : [],
        );
        const holding = [...(declared ?? [])].flatMap(([name, kind]) =>
          HeldKind.decode(kind) === undefined
            ? []
            : [{ field: Lineage.ref(table, rowId, name), name, kind }],
        );
        const logs = Settle.#logs(installation, table);
        const id = ctx.db.normalizeId(table, rowId);
        if (limit === FLIP && asked !== undefined) {
          const control = await ctx.runQuery(component.fields.driving, { table, rowId, logs });
          if (asked === control?.term) {
            const stored = id === null ? null : await ctx.db.get(table, id);
            const flipped = await ctx.runMutation(component.fields.flip, {
              table,
              rowId,
              fields,
              ...(stored === null ? {} : { holds: Settle.#holds(stored, holding) }),
              logs,
              refused: code ?? LIMIT,
              term: asked,
            });
            if (stored !== null && id !== null) {
              const patch = Settle.#shown(stored, flipped.held, holding, []);
              if (Object.keys(patch).length > 0) await ctx.db.patch(table, id, patch);
            }
            return { kind: "flipped", flipped: flipped.flipped, term: asked };
          }
        }
        const judged: GenericDocument | undefined = view.row;
        let row = id === null ? null : (judged ?? (await ctx.db.get(table, id)));
        if (id === null || row === null) {
          await ctx.runMutation(component.fields.collect, {
            rows: Rows.encode([
              {
                table,
                rowId,
                fields: [...(declared?.keys() ?? [])].map((named) =>
                  Lineage.ref(table, rowId, named),
                ),
              },
            ]),
          });
          let more = false;
          const { id: lineage } = await new Lineages(ctx, installation, ctx.db).row(
            table,
            rowId,
            undefined,
          );
          const orphans = [
            ...holding,
            ...(lineage === rowId
              ? []
              : holding.map((each) => ({
                  ...each,
                  field: Lineage.ref(table, lineage, each.name),
                }))),
          ];
          for (const { field, name, kind } of orphans) {
            const orphaned = await ctx.runMutation(component.chunks.fold, {
              field,
              table,
              rowId,
              name,
              kind,
              rest: 0,
            });
            more ||= orphaned.kind === "collected" && orphaned.more;
          }
          return { kind: "folded", more, term: 0, digests: [] };
        }
        const lineages = new Lineages(ctx, installation, ctx.db);
        const held = fields.map((each) => {
          const value = fieldValue(row ?? {}, each.name);
          return { ...each, value, seen: hashValue(Domain.PLAIN, value ?? null) };
        });
        const handed = Settle.#holds(row, holding);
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
          ...(handed.length === 0 ? {} : { holds: handed }),
          job,
          ...(limit === undefined ? {} : { limit: Math.max(limit, 1) }),
        });
        for (const { cuts, named } of folded.fields) lineages.answered(cuts, named);
        if (
          judged !== undefined &&
          (folded.held.length > 0 ||
            folded.fields.some(({ shows, adopted }) => shows === true || adopted === true))
        ) {
          row = await ctx.db.get(table, id);
          if (row === null)
            throw hostedError(EMBEDDED_SNAPSHOT_STALE, `${table} ${rowId} is gone since`);
          for (const { name, seen } of held.filter((each) =>
            folded.fields.some((opened) => opened.name === each.name),
          ))
            if (hashValue(Domain.PLAIN, fieldValue(row, name) ?? null) !== seen)
              throw hostedError(EMBEDDED_SNAPSHOT_STALE, `${table} ${rowId} moved since`);
          for (const { name } of folded.held)
            if (
              !equalValues(fieldValue(row, name) ?? null, fieldValue(judged, name) ?? null) ||
              !sameVersion(entryOf(row, name), entryOf(judged, name))
            )
              throw hostedError(EMBEDDED_SNAPSHOT_STALE, `${table} ${rowId} moved since`);
        }
        const shown = Settle.#shown(row, folded.held, holding, folded.units);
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
          shown,
          folded.rows,
        );
        return {
          kind: "folded",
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
      handler: async (ctx: Ctx, { table, rowId, rest, term, limit, failure, code, entered }) => {
        if (rest !== undefined && rest.length > 0) {
          await new Settles(ctx.scheduler).hand([{ table, rowId }, ...rest]);
          return null;
        }
        const again = async (
          next: number | undefined,
          at: number,
          failed?: string,
          digests: { field: string; digest: string }[] = [],
          enter?: true,
          flip?: string,
          control?: string,
        ): Promise<void> => {
          const job = await ctx.scheduler.runAfter(
            0,
            makeFunctionReference<"mutation", SettleArgs>(`${MODULE}:run`),
            {
              table,
              rowId,
              term: at,
              ...(next === undefined ? {} : { limit: next }),
              ...(failed === undefined ? {} : { failure: failed }),
              ...(flip === undefined ? {} : { code: flip }),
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
              ...(limit === undefined ? {} : { limit }),
              ...(code === undefined ? {} : { code }),
              ...(entered === undefined ? {} : { entered }),
            },
            { transactionLimits: limits },
          );
          if (folded.kind === "flipped" && !folded.flipped)
            throw hostedError("EMBEDDED_INVARIANT", failure ?? "a row no fold passes");
        } catch (error) {
          const control = await ctx.runQuery(component.fields.driving, {
            table,
            rowId,
            logs: Settle.#logs(installation, table),
          });
          if (Settle.#code(error) === EMBEDDED_SNAPSHOT_STALE) {
            await again(limit, control?.term ?? 0, undefined, [], true, code, control?.control);
            return null;
          }
          const flipping = limit === FLIP && term !== undefined && term === control?.term;
          const faulted = !flipping && (await Settle.#faulted(ctx, error));
          if (faulted) {
            const tried = Settle.#rows(error);
            await again(
              Math.floor(Math.min(limit ?? 2 * NARROWED, tried ?? Number.POSITIVE_INFINITY) / 2),
              control?.term ?? 0,
              errorMessage(error),
              [],
              undefined,
              Settle.#flipped(error) ?? code,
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
          await again(1, folded.term);
          return null;
        }
        if (folded.more)
          await again(
            limit === undefined || limit * 2 >= NARROWED ? undefined : limit * 2,
            folded.term,
            undefined,
            folded.digests,
            undefined,
            undefined,
            folded.control,
          );
        return null;
      },
    });
  }

  /** {@link Settled}, {@link Wedged} */
  static async #faulted(this: void, ctx: Ctx, error: unknown): Promise<boolean> {
    if (Settle.#flipped(error) !== undefined) return true;
    if (Meter.timed(error) || (await new Meter(ctx).refuse(error)) !== undefined) return true;
    const code = Settle.#code(error);
    return code === "EMBEDDED_INVALID_ARGUMENT" || code === "EMBEDDED_INADMISSIBLE";
  }

  /** {@link Settled} */
  static #rows(this: void, error: unknown): number | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data: unknown = error.data;
    if (typeof data !== "object" || data === null) return undefined;
    const rows: unknown = Reflect.get(data, "rows");
    return typeof rows === "number" ? rows : undefined;
  }

  /** {@link Settled} */
  static #flipped(this: void, error: unknown): string | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data: unknown = error.data;
    if (typeof data !== "object" || data === null) return undefined;
    const flip: unknown = Reflect.get(data, "code");
    return Reflect.get(data, "embeddedFlip") === true && typeof flip === "string"
      ? flip
      : undefined;
  }

  /** {@link Wedged} */
  static #written(this: void, error: unknown, rows: number, judged: boolean): unknown {
    const typed = error instanceof EmbeddedError || error instanceof ConvexError;
    const code = error instanceof EmbeddedError ? error.data.code : Settle.#code(error);
    const refused = typed
      ? code === LIMIT || code === "EMBEDDED_INVALID_ARGUMENT"
      : judged && error instanceof Error;
    return refused ? new ConvexError({ code: LIMIT, embeddedFlip: true, rows }) : error;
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

  /** {@link Slice} */
  static #logs(this: void, installation: Installation, table: string): Logs {
    const kinds = [...(installation.kinds.get(table)?.values() ?? [])];
    return {
      logged: kinds.some((kind) => HeldKind.decode(kind) === undefined),
      held: kinds.some((kind) => HeldKind.decode(kind) !== undefined),
    };
  }

  /** {@link Slice} */
  static #holds(
    this: void,
    row: GenericDocument,
    fields: readonly { name: string; kind: Kind }[],
  ): { name: string; kind: Kind; value: Value; rest: number; entry?: Version }[] {
    return fields.map(({ name, kind }) => {
      const entry = entryOf(row, name);
      return {
        name,
        kind,
        value: valueOf(row, name, kind),
        rest: Folds.rest(row, name),
        ...(entry === undefined ? {} : { entry }),
      };
    });
  }

  /** {@link Versioned} */
  static #shown(
    this: void,
    row: GenericDocument,
    held: readonly { name: string; shown: boolean; version?: Version; value?: Value }[],
    fields: readonly { name: string; kind: Kind }[],
    units: readonly Placement[],
  ): Record<string, Value> {
    const patch: Record<string, Value> = {};
    const versions: Record<string, Value> = {};
    for (const { name, shown, version, value } of held) {
      const kind = fields.find((each) => each.name === name)?.kind;
      if (version === undefined || kind === undefined) continue;
      const moved = value ?? null;
      if (shown && shows(row, name, kind, moved)) patch[name] = moved;
      versions[name] = { counter: version.counter, nonce: version.nonce };
    }
    if (Object.keys(versions).length === 0 && units.length === 0) return patch;
    const embedded = Embedded.decode(row);
    return {
      ...patch,
      [EMBEDDED]:
        decodeValue(embedded.with({ ...embedded.versions, ...versions }).placing(units).value) ??
        {},
    };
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
