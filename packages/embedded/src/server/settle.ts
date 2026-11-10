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
import { ConvexError, type GenericId, type Infer, v, type Value } from "convex/values";

import { Meter } from "../component/meter";
import { Cuts, type Cut } from "../component/sequenced/cut";
import { Lineage } from "../component/sequenced/lineage";
import type { Tailed } from "../component/sequenced/tail";
import { Domain } from "../lib/domain";
import { errorMessage, hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import type { Usage } from "../lib/limit";
import { fieldValue } from "../schema/field";
import type { EmbeddedSchema } from "../schema/define";
import type { DefineEmbeddedOptions } from "./define";
import { bounded } from "./capture";
import { Identities } from "./identities";
import { Installation } from "./installation";
import { Lineages } from "./lineage";
import { Transport } from "./transport";
import type {
  Adopted,
  Control,
  Exit,
  Seeded,
  Settled,
  Shown,
  Unmoved,
  Wedged,
  Woken,
} from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type Snapped = { row: GenericDocument | null; at: bigint };

const settleArgs = {
  ref: v.string(),
  term: v.optional(v.number()),
  limit: v.optional(v.number()),
  failure: v.optional(v.string()),
  entered: v.optional(v.literal(true)),
};
const foldArgs = {
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  ref: v.string(),
  limit: v.optional(v.number()),
  entered: v.optional(v.literal(true)),
};
const foldReturns = v.object({
  more: v.boolean(),
  term: v.number(),
  digest: v.optional(v.string()),
});
type Folded = Infer<typeof foldReturns>;
const ownerValidator = v.object({ table: v.string(), rowId: v.string(), name: v.string() });
const drivingReturns = v.object({
  live: v.boolean(),
  term: v.optional(v.number()),
  owner: v.optional(ownerValidator),
});
type Driving = Infer<typeof drivingReturns>;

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

type Named = {
  table: string;
  rowId: string;
  field: string;
  ref: string;
  limit?: number;
  entered?: true;
};

/** {@link Settled}, {@link Exit} */
export class Settle<Schema extends EmbeddedSchema = EmbeddedSchema> {
  static readonly ROW = makeFunctionReference<"query", { table: string; id: string }, Snapped>(
    `${MODULE}:row`,
  );
  readonly #installation: Installation;

  /** {@link Stale} */
  readonly row: RegisteredQuery<"internal", { table: string; id: string }, Promise<Snapped>> =
    internalQueryGeneric({
      args: { table: v.string(), id: v.string() },
      handler: async (ctx: GenericQueryCtx<GenericDataModel>, { table, id }) => {
        const held = ctx.db.normalizeId(table, id);
        const row = held === null ? null : await ctx.db.get(table, held);
        return { row, at: ctx.meta.getSnapshotTs() };
      },
    });

  /** {@link Stale}, {@link Snapshot} */
  static async found(ctx: Ctx, table: string, rowId: string): Promise<GenericDocument | null> {
    const { row, at } = await ctx.runQuery(
      Settle.ROW,
      { table, id: rowId },
      { useStaleSnapshot: true },
    );
    if (row !== null && at === ctx.meta.getSnapshotTs()) return row;
    const id = ctx.db.normalizeId(table, rowId);
    return id === null ? null : await ctx.db.get(table, id);
  }

  /** {@link Exit} */
  readonly driving: RegisteredQuery<"internal", { ref: string; at: bigint }, Promise<Driving>>;

  /** {@link Adopted}, {@link Control}, {@link Unmoved} */
  readonly fold: RegisteredMutation<"internal", Named, Promise<Folded>>;

  /** {@link Exit}, {@link Wedged} */
  readonly run: RegisteredMutation<
    "internal",
    { ref: string; term?: number; limit?: number; failure?: string },
    Promise<null>
  >;

  constructor(options: Omit<DefineEmbeddedOptions<Schema>, "manifest">) {
    const installation = new Installation(options);
    this.#installation = installation;
    const { component } = installation;
    this.driving = internalQueryGeneric({
      args: { ref: v.string(), at: v.int64() },
      returns: drivingReturns,
      handler: async (ctx: GenericQueryCtx<GenericDataModel>, { ref, at }) => {
        const control = await ctx.runQuery(component.fields.control, { field: ref });
        if (control === null) return { live: false, term: 0 };
        const { owner, term, job } = control;
        if (ctx.meta.getSnapshotTs() < at) return { live: false, owner };
        const id =
          job === undefined ? null : ctx.db.system.normalizeId("_scheduled_functions", job);
        const held = id === null ? null : await ctx.db.system.get("_scheduled_functions", id);
        const live = held?.state.kind === "pending" || held?.state.kind === "inProgress";
        return { live, term, owner };
      },
    });
    this.fold = internalMutationGeneric({
      args: foldArgs,
      returns: foldReturns,
      handler: async (ctx: Ctx, { table, rowId, field, ref, limit, entered }) => {
        const kind = installation.kinds.get(table)?.get(field);
        if (kind === undefined)
          throw hostedError("EMBEDDED_INVARIANT", `no field ${table}.${field} is declared`);
        const valueOf = (doc: GenericDocument) => fieldValue(doc, field) as Value | undefined;
        const id = ctx.db.normalizeId(table, rowId);
        let row =
          id === null
            ? null
            : entered === true
              ? await ctx.db.get(table, id)
              : await Settle.found(ctx, table, rowId);
        if (id === null || row === null) {
          await ctx.runMutation(component.fields.collect, {
            table,
            rowId,
            fields: [...(installation.kinds.get(table)?.keys() ?? [])].map((named) =>
              Lineage.ref(table, rowId, named),
            ),
          });
          return { more: false, term: 0 };
        }
        let value = valueOf(row);
        let seen = hashValue(Domain.PLAIN, value ?? null);
        const reread = async (): Promise<GenericDocument> => {
          const held = await ctx.db.get(table, id);
          if (held === null)
            throw hostedError("EMBEDDED_SNAPSHOT_STALE", `${table} ${rowId} is gone since`);
          return held;
        };
        const fold = async (tail?: Tailed) =>
          await ctx.runMutation(component.fields.fold, {
            field: ref,
            kind,
            seen,
            ...(limit === undefined ? {} : { limit }),
            ...(tail === undefined ? {} : { tail }),
          });
        let folded = await fold();
        if (folded.moved === true) {
          row = await reread();
          value = valueOf(row);
          seen = hashValue(Domain.PLAIN, value ?? null);
          const tail = await ctx.runMutation(component.fields.adopt, {
            field: ref,
            owner: { table, rowId, name: field },
            kind,
            ...(value === undefined
              ? {}
              : {
                  value: await new Lineages(ctx, installation).lineage(
                    table,
                    field,
                    value,
                    ref,
                    value,
                  ),
                }),
            digest: seen,
          });
          folded = { ...(await fold(tail)), more: true };
        }
        const { cuts, more, term, shows } = folded;
        if (shows === true) {
          row = await reread();
          if (hashValue(Domain.PLAIN, valueOf(row) ?? null) !== seen)
            throw hostedError("EMBEDDED_SNAPSHOT_STALE", `${table} ${rowId} moved since`);
        }
        const digest = await this.#render(ctx, table, id, field, cuts, { row, value, seen });
        return { more, term, ...(digest === undefined ? {} : { digest }) };
      },
    });
    this.run = internalMutationGeneric({
      args: settleArgs,
      returns: v.null(),
      handler: async (ctx: Ctx, { ref, term, limit, failure, entered }) => {
        const again = async (
          next: number | undefined,
          at: number,
          failed?: string,
          digest?: string,
          enter?: true,
        ): Promise<void> => {
          const job = await ctx.scheduler.runAfter(
            0,
            makeFunctionReference<"mutation">(`${MODULE}:run`),
            {
              ref,
              term: at,
              ...(next === undefined ? {} : { limit: next }),
              ...(failed === undefined ? {} : { failure: failed }),
              ...(enter === undefined ? {} : { entered: enter }),
            },
          );
          await ctx.runMutation(component.fields.hand, {
            field: ref,
            term: at,
            job,
            ...(digest === undefined ? {} : { digest }),
          });
        };
        const view = await ctx.runQuery(
          makeFunctionReference<"query", { ref: string; at: bigint }, Driving>(`${MODULE}:driving`),
          { ref, at: ctx.meta.getSnapshotTs() },
          { useStaleSnapshot: true },
        );
        const owner =
          view.owner ?? (await ctx.runQuery(component.fields.control, { field: ref }))?.owner;
        if (owner === undefined) return null;
        const mine = term !== undefined && term === view.term;
        if (!mine && view.live) return null;
        const { table, rowId, name: field } = owner;
        const flipping = limit === FLIP && mine;
        const held: Named = {
          table,
          rowId,
          field,
          ref,
          ...(limit === undefined ? {} : { limit: Math.max(limit, 1) }),
          ...(entered === undefined ? {} : { entered }),
        };
        let folded: Folded;
        try {
          const limits = await new Meter(ctx).within(HELD, HELD);
          if (typeof limits === "string") throw hostedError("EMBEDDED_INVARIANT", limits);
          if (flipping) {
            const kind = installation.kinds.get(table)?.get(field);
            const flipped = await ctx.runMutation(
              component.fields.flip,
              { field: ref, kind, term },
              { transactionLimits: limits },
            );
            if (!flipped)
              throw hostedError("EMBEDDED_INVARIANT", failure ?? "a row no fold passes");
            await again(1, term);
            return null;
          }
          folded = await ctx.runMutation(
            makeFunctionReference<"mutation", Named, Folded>(`${MODULE}:fold`),
            held,
            { transactionLimits: limits },
          );
        } catch (error) {
          const control = await ctx.runQuery(component.fields.control, { field: ref });
          if (Settle.#code(error) === "EMBEDDED_SNAPSHOT_STALE") {
            await again(limit, control?.term ?? 0, undefined, undefined, true);
            return null;
          }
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
            field: ref,
            message: errorMessage(error),
          });
          return null;
        }
        if (folded.more)
          await again(
            limit === undefined || limit * 2 >= NARROWED ? undefined : limit * 2,
            folded.term,
            undefined,
            folded.digest,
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

  /** {@link Woken} */
  static async wake(this: void, ctx: Pick<Ctx, "scheduler">, ref: string): Promise<void> {
    await ctx.scheduler.runAfter(0, makeFunctionReference<"mutation">(`${MODULE}:run`), { ref });
  }

  /** {@link Seeded}, {@link Capability} */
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
    const declared = fields.filter(({ table, field }) => installation.kinds.get(table)?.has(field));
    const identity = await Identities.of(ctx);
    const writes = [];
    for (const { table, rowId, field, digest, cap, upTo } of declared) {
      const kind = installation.kinds.get(table)?.get(field);
      if (kind === undefined) continue;
      const id = ctx.db.normalizeId(table, rowId);
      const row = id === null ? null : await ctx.db.get(table, id);
      const held = row === null ? undefined : (fieldValue(row, field) as Value | undefined);
      const ref = Lineage.ref(table, rowId, field);
      const value =
        held === undefined ? undefined : await lineages.lineage(table, field, held, ref, held);
      const renders = hashValue(Domain.PLAIN, held ?? null);
      writes.push({
        field: ref,
        owner: { table, rowId, name: field },
        ...(cap === undefined ? {} : { cap }),
        ...(upTo === undefined ? {} : { upTo }),
        named: digest,
        ...(row === null ||
        (digest !== renders && digest !== hashValue(Domain.PLAIN, value ?? null))
          ? {}
          : { proof: { kind, ...(value === undefined ? {} : { value }), digest: renders } }),
      });
    }
    const answers = await ctx.runMutation(installation.component.fields.seed, {
      ...(identity === undefined ? {} : { identity }),
      writes,
    });
    const out = [];
    for (const { seeded, ...grant } of answers) {
      if (seeded) await Settle.wake(ctx, grant.field);
      out.push(grant);
    }
    return out;
  }

  /** {@link Settled}, {@link Shown}: a fold that leaves the row's value as it is writes nothing ({@link Unmoved}). */
  async #render(
    ctx: Ctx,
    table: string,
    id: GenericId<string>,
    field: string,
    cuts: readonly Cut[],
    { row, value: held, seen }: { row: GenericDocument; value: Value | undefined; seen: string },
  ): Promise<string | undefined> {
    if (cuts.length === 0) return undefined;
    const moved = Cuts.apply(held, cuts);
    const value =
      moved === undefined
        ? undefined
        : await new Lineages(ctx, this.#installation).hosted(table, field, moved);
    const digest = hashValue(Domain.PLAIN, value ?? null);
    if (digest === seen) return undefined;
    const patched: GenericDocument = { ...row };
    if (value === undefined) delete patched[field];
    else patched[field] = value;
    bounded(patched, id.length);
    await ctx.db.patch(table, id, { [field]: value });
    return digest;
  }
}
