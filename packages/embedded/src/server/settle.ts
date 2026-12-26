import {
  type FunctionReference,
  type GenericDataModel,
  type GenericMutationCtx,
  internalMutationGeneric,
  type RegisteredMutation,
} from "convex/server";
import { v } from "convex/values";

import { Lineage } from "../component/sequenced/lineage";
import { Domain } from "../lib/domain";
import { hashValue } from "../lib/hash";
import { fieldValue } from "../schema/field";
import { Folds } from "./folds";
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
  Collected,
  Control,
  Seeded,
  Settled,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Unlogged } from "../../../../docs/spec/fields/merge.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";
import type { Minted } from "../../../../docs/spec/sync/reset.md";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link Settled} */
/** {@link Settled}, {@link Control} */
export class Settle {
  readonly rows: Folds["rows"];

  /** {@link Stale}, {@link Snapshot}, {@link Collected} */
  static async stand(
    ctx: Ctx,
    rows: readonly { table: string; rowId: string }[],
  ): Promise<boolean[]> {
    if (rows.length === 0) return [];
    const { rows: read, at } = await new Settles(ctx).read(
      rows.map(({ table, rowId }) => ({ table, id: rowId })),
      true,
    );
    const current = at === ctx.meta.getSnapshotTs();
    return rows.map((_, at) => !current || (read[at] !== null && read[at] !== undefined));
  }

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
    return answers.map(({ field, cap, upTo }) => ({ field, cap, upTo }));
  }
}
