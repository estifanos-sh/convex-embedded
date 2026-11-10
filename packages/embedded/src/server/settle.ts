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
  ref: v.string(),
  term: v.optional(v.number()),
  limit: v.optional(v.number()),
  entered: v.optional(v.literal(true)),
};
const foldReturns = v.union(
  v.object({ kind: v.literal("exit") }),
  v.object({ kind: v.literal("flipped"), flipped: v.boolean(), term: v.number() }),
  v.object({
    kind: v.literal("folded"),
    more: v.boolean(),
    term: v.number(),
    digest: v.optional(v.string()),
  }),
);
type Folded = Infer<typeof foldReturns>;
const drivingArgs = {
  ref: v.string(),
  at: v.int64(),
  term: v.optional(v.number()),
  entered: v.optional(v.literal(true)),
  flip: v.optional(v.literal(true)),
};
type Driving = {
  exit: boolean;
  owner?: { table: string; rowId: string; name: string };
  row?: GenericDocument;
};
type Asking = ObjectType<typeof drivingArgs>;
type Asked = ObjectType<typeof foldArgs>;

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

  /** {@link Exit}, {@link Unmoved} */
  readonly driving: RegisteredQuery<"internal", Asking, Promise<Driving>>;

  /** {@link Adopted}, {@link Control}, {@link Unmoved} */
  readonly fold: RegisteredMutation<"internal", Asked, Promise<Folded>>;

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
      args: drivingArgs,
      handler: async (
        ctx: GenericQueryCtx<GenericDataModel>,
        { ref, at, term, entered, flip },
      ): Promise<Driving> => {
        const control = await ctx.runQuery(component.fields.control, { field: ref });
        if (control === null) return { exit: false };
        const { owner, term: held, job } = control;
        if (ctx.meta.getSnapshotTs() < at) return { exit: false, owner };
        const id =
          job === undefined ? null : ctx.db.system.normalizeId("_scheduled_functions", job);
        const scheduled = id === null ? null : await ctx.db.system.get("_scheduled_functions", id);
        const live = scheduled?.state.kind === "pending" || scheduled?.state.kind === "inProgress";
        if (live && term !== held) return { exit: true, owner };
        const judged = entered !== true && !(flip === true && term === held);
        const rowId = judged ? ctx.db.normalizeId(owner.table, owner.rowId) : null;
        const row = rowId === null ? null : await ctx.db.get(owner.table, rowId);
        return { exit: false, owner, ...(row === null ? {} : { row }) };
      },
    });
    this.fold = internalMutationGeneric({
      args: foldArgs,
      returns: foldReturns,
      handler: async (ctx: Ctx, { ref, term: asked, limit, entered }): Promise<Folded> => {
        const view = await ctx.runQuery(
          makeFunctionReference<"query", Asking, Driving>(`${MODULE}:driving`),
          {
            ref,
            at: ctx.meta.getSnapshotTs(),
            ...(asked === undefined ? {} : { term: asked }),
            ...(entered === undefined ? {} : { entered }),
            ...(limit === FLIP ? { flip: true as const } : {}),
          },
          { useStaleSnapshot: true },
        );
        if (view.exit) return { kind: "exit" };
        const control =
          view.owner === undefined || limit === FLIP
            ? await ctx.runQuery(component.fields.control, { field: ref })
            : null;
        const owner = view.owner ?? control?.owner;
        if (owner === undefined) return { kind: "exit" };
        const { table, rowId, name: field } = owner;
        const kind = installation.kinds.get(table)?.get(field);
        if (limit === FLIP && asked !== undefined && asked === control?.term) {
          const flipped = await ctx.runMutation(component.fields.flip, {
            field: ref,
            kind,
            term: asked,
          });
          return { kind: "flipped", flipped, term: asked };
        }
        if (kind === undefined)
          throw hostedError("EMBEDDED_INVARIANT", `no field ${table}.${field} is declared`);
        const valueOf = (doc: GenericDocument) => fieldValue(doc, field) as Value | undefined;
        const id = ctx.db.normalizeId(table, rowId);
        const judged: GenericDocument | undefined = view.row;
        let row = id === null ? null : (judged ?? (await ctx.db.get(table, id)));
        if (id === null || row === null) {
          await ctx.runMutation(component.fields.collect, {
            table,
            rowId,
            fields: [...(installation.kinds.get(table)?.keys() ?? [])].map((named) =>
              Lineage.ref(table, rowId, named),
            ),
          });
          return { kind: "folded", more: false, term: 0 };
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
            ...(limit === undefined ? {} : { limit: Math.max(limit, 1) }),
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
        return { kind: "folded", more, term, ...(digest === undefined ? {} : { digest }) };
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
        let folded: Folded;
        try {
          const limits = await new Meter(ctx).within(HELD, HELD);
          if (typeof limits === "string") throw hostedError("EMBEDDED_INVARIANT", limits);
          folded = await ctx.runMutation(
            makeFunctionReference<"mutation", Asked, Folded>(`${MODULE}:fold`),
            {
              ref,
              ...(term === undefined ? {} : { term }),
              ...(limit === undefined ? {} : { limit }),
              ...(entered === undefined ? {} : { entered }),
            },
            { transactionLimits: limits },
          );
          if (folded.kind === "flipped" && !folded.flipped)
            throw hostedError("EMBEDDED_INVARIANT", failure ?? "a row no fold passes");
        } catch (error) {
          const control = await ctx.runQuery(component.fields.control, { field: ref });
          if (Settle.#code(error) === "EMBEDDED_SNAPSHOT_STALE") {
            await again(limit, control?.term ?? 0, undefined, undefined, true);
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
            field: ref,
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
