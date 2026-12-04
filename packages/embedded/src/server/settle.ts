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
import {
  ConvexError,
  type GenericId,
  type Infer,
  type ObjectType,
  v,
  type Value,
} from "convex/values";

import { Meter } from "../component/meter";
import { Cuts, type Cut } from "../component/sequenced/cut";
import { Lineage } from "../component/sequenced/lineage";
import { Rows } from "../component/sequenced/dropped";
import { Domain } from "../lib/domain";
import { EMBEDDED_SNAPSHOT_STALE, errorMessage, hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import type { Usage } from "../lib/limit";
import { fieldValue } from "../schema/field";
import { bounded } from "./capture";
import { Folds } from "./folds";
import { HeldKind } from "./held";
import { Installation } from "./installation";
import { Serialized } from "./serialized";
import { Settles } from "./settles";
import { Lineages } from "./lineage";
import { Principal } from "./principal";
import { Remint } from "./remint";
import type { ModuleOptions } from "./module";
import { Transport } from "./transport";
import type {
  Adopted,
  Collected,
  Control,
  Exit,
  Seeded,
  Settled,
  Shown,
  Snapshot,
  Unmoved,
  Wedged,
} from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Unlogged } from "../../../../docs/spec/fields/merge.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";
import type { Minted } from "../../../../docs/spec/sync/reset.md";

type Ctx = GenericMutationCtx<GenericDataModel>;

const settleArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  term: v.optional(v.number()),
  limit: v.optional(v.number()),
  failure: v.optional(v.string()),
  entered: v.optional(v.literal(true)),
});
const foldArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  term: v.optional(v.number()),
  limit: v.optional(v.number()),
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
/** What a settle's stale read decided: an exit, or the term its fold runs at and the row it
 * judged. */
type Driving = {
  exit: boolean;
  term?: number;
  row?: GenericDocument;
};
type Asking = ObjectType<ReturnType<typeof drivingArgs>>;
type Asked = ObjectType<ReturnType<typeof foldArgs>>;
type Settling = ObjectType<ReturnType<typeof settleArgs>>;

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

/** {@link Settled}, {@link Exit} */
export class Settle {
  /** {@link Folds.rows} */
  readonly rows: Folds["rows"];

  /** {@link Stale}, {@link Snapshot}, {@link Collected}: of each of `rows`, whether it stands,
   * read on the stale snapshot alone: a row that snapshot lacks is gone only where it is the
   * transaction's own. */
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

  /** {@link Exit}, {@link Unmoved} */
  readonly driving: RegisteredQuery<"internal", Asking, Promise<Driving>>;

  /** {@link Adopted}, {@link Control}, {@link Unmoved} */
  readonly fold: RegisteredMutation<"internal", Asked, Promise<Folded>>;

  /** {@link Exit}, {@link Wedged}: one settle of a row's field-log fields. */
  readonly run: RegisteredMutation<"internal", Settling, Promise<null>>;

  /** The settle of the fields held as chunks. */
  readonly folds: Folds;

  /** {@link Minted}: one step of a reset's minting of the rows again. */
  readonly remint: RegisteredMutation<"internal", { slice: number }, Promise<null>>;

  constructor({ component, analysis, contexts }: Omit<ModuleOptions, "manifest">) {
    const installation = new Installation({
      component,
      schema: new Serialized(analysis),
      contexts,
    });
    this.folds = new Folds(installation);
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
    this.driving = internalQueryGeneric({
      get args() {
        return drivingArgs();
      },
      handler: async (
        ctx: GenericQueryCtx<GenericDataModel>,
        { table, rowId, at, job: self, term, entered, flip },
      ): Promise<Driving> => {
        const control = await ctx.runQuery(component.fields.driving, { table, rowId });
        if (control === null) return { exit: false };
        const { term: held, job, bound, stepping, next } = control;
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
      handler: async (ctx: Ctx, { table, rowId, term: asked, limit, entered }): Promise<Folded> => {
        const job = (await ctx.meta.getRequestMetadata()).scheduledFunctionId;
        if (job === null) throw hostedError("EMBEDDED_INVARIANT", "a settle runs only as a job");
        const view = await ctx.runQuery(
          makeFunctionReference<"query", Asking, Driving>(`${MODULE}:driving`),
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
        if (limit === FLIP && asked !== undefined) {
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
        const id = ctx.db.normalizeId(table, rowId);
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
          return { kind: "folded", more: false, term: 0, digests: [] };
        }
        const lineages = new Lineages(ctx, installation);
        const held = fields.map((each) => {
          const value = fieldValue(row ?? {}, each.name);
          return { ...each, value, seen: hashValue(Domain.PLAIN, value ?? null) };
        });
        const folded = await ctx.runMutation(component.fields.fold, {
          table,
          rowId,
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
          ...(limit === undefined ? {} : { limit: Math.max(limit, 1) }),
        });
        for (const { cuts, named } of folded.fields) lineages.answered(cuts, named);
        if (folded.fields.some(({ shows, adopted }) => shows === true || adopted === true)) {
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
        );
        return { kind: "folded", more: folded.more, term: folded.term, digests };
      },
    });
    this.run = internalMutationGeneric({
      get args() {
        return settleArgs();
      },
      get returns() {
        return v.null();
      },
      handler: async (ctx: Ctx, { table, rowId, term, limit, failure, entered }) => {
        const again = async (
          next: number | undefined,
          at: number,
          failed?: string,
          digests: { field: string; digest: string }[] = [],
          enter?: true,
        ): Promise<void> => {
          const job = await ctx.scheduler.runAfter(
            0,
            makeFunctionReference<"mutation", Settling>(`${MODULE}:run`),
            {
              table,
              rowId,
              term: at,
              ...(next === undefined ? {} : { limit: next }),
              ...(failed === undefined ? {} : { failure: failed }),
              ...(enter === undefined ? {} : { entered: enter }),
            },
          );
          await ctx.runMutation(component.fields.hand, { table, rowId, term: at, job, digests });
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
              ...(entered === undefined ? {} : { entered }),
            },
            { transactionLimits: limits },
          );
          if (folded.kind === "flipped" && !folded.flipped)
            throw hostedError("EMBEDDED_INVARIANT", failure ?? "a row no fold passes");
        } catch (error) {
          const control = await ctx.runQuery(component.fields.driving, { table, rowId });
          if (Settle.#code(error) === EMBEDDED_SNAPSHOT_STALE) {
            await again(limit, control?.term ?? 0, undefined, [], true);
            return null;
          }
          const flipping = limit === FLIP && term !== undefined && term === control?.term;
          const faulted = !flipping && (await Settle.#faulted(ctx, error));
          if (faulted) {
            await again(
              limit === undefined ? NARROWED : Math.floor(limit / 2),
              control?.term ?? 0,
              errorMessage(error),
            );
            return null;
          }
          await ctx.runMutation(component.fields.wedge, {
            table,
            rowId,
            message: errorMessage(error),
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

  static #code(this: void, error: unknown): unknown {
    if (!(error instanceof ConvexError)) return undefined;
    const { code } = (error.data ?? {}) as { code?: unknown };
    return code;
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
    const lineages = new Lineages(ctx, installation);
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
    const woken = new Set<string>();
    for (const { seeded, ...grant } of answers) {
      const owner = writes.find(({ field }) => field === grant.field)?.owner;
      const row = owner === undefined ? undefined : `${owner.table}\u0000${owner.rowId}`;
      if (seeded && owner !== undefined && row !== undefined && !woken.has(row)) {
        woken.add(row);
        await new Settles(ctx.scheduler).logged(owner.table, owner.rowId);
      }
      out.push(grant);
    }
    return out;
  }

  /** {@link Settled}, {@link Shown}: the row written once for every field the fold moved; a fold
   * that leaves a field's value as it is writes nothing of it ({@link Unmoved}). */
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
  ): Promise<{ field: string; digest: string }[]> {
    const digests: { field: string; digest: string }[] = [];
    const patch: Record<string, Value | undefined> = {};
    const patched: GenericDocument = { ...row };
    for (const { field, name, value: held, seen, cuts } of fields) {
      const moved = Cuts.apply(held, cuts);
      const value = moved === undefined ? undefined : await lineages.hosted(table, name, moved);
      const digest = hashValue(Domain.PLAIN, value ?? null);
      if (digest === seen) continue;
      digests.push({ field, digest });
      patch[name] = value;
      if (value === undefined) delete patched[name];
      else patched[name] = value;
    }
    if (digests.length === 0) return digests;
    bounded(patched, id.length);
    await ctx.db.patch(table, id, patch);
    return digests;
  }
}
