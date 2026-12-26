import {
  type FunctionReference,
  type GenericDataModel,
  type GenericMutationCtx,
  internalMutationGeneric,
  type RegisteredMutation,
} from "convex/server";
import { v } from "convex/values";

import { Folds } from "./folds";
import { pathReference } from "./hosted";
import { Installation } from "./installation";
import { Serialized } from "./serialized";
import { Settles } from "./settles";
import { Remint } from "./remint";
import type { ModuleOptions } from "./module";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";
import type { Collected, Control, Settled, Snapshot } from "../../../../docs/spec/fields/log.yaml";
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
}
