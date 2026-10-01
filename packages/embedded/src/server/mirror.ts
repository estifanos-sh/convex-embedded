import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import type { Installation } from "./installation";

/** A field an edit or insert reached, with the text it starts as when an insert seeds it. */
type Edited = { table: string; rowId: string; field: string; value?: unknown };

/**
 * The plain copy of a collaborative text that a search index searches, kept in its app row so
 * Convex's own search index covers it: each edit that lands rewrites it with the rendered text, in
 * the mutation's transaction.
 */
export class Mirror {
  constructor(
    private readonly ctx: GenericMutationCtx<GenericDataModel>,
    private readonly installation: Installation,
  ) {}

  /** Rewrites the copy of every edited text a search index of its table searches. */
  async write(edited: Iterable<Edited>): Promise<void> {
    const rows = new Map<string, Edited & { fields: string[] }>();
    for (const at of edited) {
      if (this.installation.mirrored.get(at.table)?.has(at.field) !== true) continue;
      if (typeof at.value === "string") {
        const id = this.ctx.db.normalizeId(at.table, at.rowId);
        if (id !== null) await this.ctx.db.patch(id, { [at.field]: at.value });
        continue;
      }
      const key = `${at.table}\u0000${at.rowId}`;
      const row = rows.get(key) ?? {
        table: at.table,
        rowId: at.rowId,
        field: at.field,
        fields: [],
      };
      if (!row.fields.includes(at.field)) row.fields.push(at.field);
      rows.set(key, row);
    }
    if (rows.size === 0) return;
    const rendered = await this.ctx.runQuery(this.installation.component.protocol.materialize, {
      rows: [...rows.values()].map(({ table, rowId, fields }) => ({ table, rowId, fields })),
    });
    for (const { table, rowId, values } of rendered) {
      const id = this.ctx.db.normalizeId(table, rowId);
      if (id === null || (await this.ctx.db.get(id)) === null) continue;
      const fields = rows.get(`${table}\u0000${rowId}`)?.fields ?? [];
      const patch: Record<string, string> = {};
      for (const field of fields) {
        const value: unknown = (values as Record<string, unknown>)[field];
        if (typeof value === "string") patch[field] = value;
      }
      await this.ctx.db.patch(id, patch);
    }
  }
}
