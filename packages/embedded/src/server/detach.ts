import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import type { Installation } from "./installation";
import type { Detach as DetachLaw } from "../../../../docs/spec/mutations/delete.yaml";
import type { Elsewhere } from "../../../../docs/spec/sync/drift.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type Limits = { [limit: string]: number };

/** Deleted rows' collaborative fields handed to the component for collection ({@link DetachLaw}). */
export class Detach {
  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
  ) {}

  /**
   * The collaborative fields of each of `rows`, deleted, detached for collection, with where the
   * versions of its searched texts go, which its delete settles.
   */
  async rows(rows: readonly { table: string; rowId: string }[], limits?: Limits): Promise<void> {
    const { component, mergeFields, searched } = this.installation;
    const detached = [];
    for (const { table, rowId } of rows) {
      const fields = [...(mergeFields.get(table)?.keys() ?? [])];
      if (fields.length === 0) continue;
      const search = [...(searched.get(table) ?? [])].map((field) => ({ table, id: rowId, field }));
      detached.push({ table, rowId, fields, ...(search.length === 0 ? {} : { search }) });
    }
    if (detached.length > 0)
      await this.ctx.runMutation(
        component.sequencer.detach,
        { rows: detached, ...(await this.installation.search.handed()) },
        limits === undefined ? {} : { transactionLimits: limits },
      );
  }

  /** {@link Elsewhere}: the rows of `fields` the component holds undetached that are gone. */
  async gone(fields: readonly string[], limits?: Limits): Promise<void> {
    if (fields.length === 0) return;
    const attached = await this.ctx.runQuery(
      this.installation.component.sequencer.attached,
      { fields: [...fields] },
      limits === undefined ? {} : { transactionLimits: limits },
    );
    const gone = [];
    for (const row of attached) {
      const id = this.ctx.db.normalizeId(row.table, row.rowId);
      if (id === null || (await this.ctx.db.get(id)) === null) gone.push(row);
    }
    await this.rows(gone, limits);
  }
}
