import type { GenericDataModel, GenericMutationCtx, GenericQueryCtx } from "convex/server";

import { TableNumber } from "../lib/table";
import type { Installation } from "./installation";

interface Entry {
  readonly table: string;
  readonly number: number;
}

/**
 * The deployment table number of each replicated table, which sizes every id the table gives a
 * row. A number is found by `normalizeId` (`TableNumber.find`) once per table and kept in the
 * component's `tableNumbers`; a kept number whose id no longer normalizes for its table belongs
 * to a table since deleted and recreated, and is found again. A query cannot write, so only a
 * push finds what is missing, and an answer before it leaves that table out.
 */
export class Numbers {
  constructor(private readonly installation: Installation) {}

  /** The kept numbers that still name their tables, one `normalizeId` each. */
  async read(ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery">): Promise<Entry[]> {
    const kept = await this.kept(ctx);
    return this.installation.tableNames.flatMap((table) => {
      const number = kept.get(table);
      return number !== undefined && Numbers.names(ctx, table, number) ? [{ table, number }] : [];
    });
  }

  /** Finds and keeps the number of each replicated table not kept, or kept stale. */
  async fill(ctx: GenericMutationCtx<GenericDataModel>): Promise<void> {
    const kept = await this.kept(ctx);
    const found = this.installation.tableNames.flatMap((table) => {
      const number = kept.get(table);
      if (number !== undefined && Numbers.names(ctx, table, number)) return [];
      const fresh = TableNumber.find((id) => ctx.db.normalizeId(table, id) !== null);
      return fresh === undefined ? [] : [{ table, number: fresh }];
    });
    if (found.length > 0)
      await ctx.runMutation(this.installation.component.tables.write, { entries: found });
  }

  private async kept(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
  ): Promise<Map<string, number>> {
    const entries = await ctx.runQuery(this.installation.component.tables.read, {});
    return new Map(entries.map(({ table, number }) => [table, number]));
  }

  private static names(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db">,
    table: string,
    number: number,
  ): boolean {
    return ctx.db.normalizeId(table, TableNumber.id(number)) !== null;
  }
}
