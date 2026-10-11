import type { Infer } from "convex/values";

import { Fields } from "./merge/field";
import { Materialize } from "./materialize";
import { mirrorRequestValidator, mirroredValidator } from "./model";
import type { QueryCtx } from "./server";

type MirrorRequest = Infer<typeof mirrorRequestValidator>;
type Mirror = Infer<typeof mirroredValidator>;

/**
 * What a mutation's copy of each row needs once its groups landed: every named field's sync
 * state, and the rendered value of each field in `render`.
 */
export class Mirrored {
  constructor(private readonly ctx: QueryCtx) {}

  async read(rows: readonly MirrorRequest[]): Promise<Mirror[]> {
    const fields = new Fields(this.ctx);
    const rendered = await new Materialize(this.ctx).read(
      rows.flatMap(({ table, rowId, render, shapes }) =>
        render.length === 0
          ? []
          : [{ table, rowId, fields: render, ...(shapes === undefined ? {} : { shapes }) }],
      ),
    );
    const values = new Map(
      rendered.map((each) => [`${each.table}\u0000${each.rowId}`, each.values]),
    );
    return await Promise.all(
      rows.map(async ({ table, rowId, fields: names }) => ({
        table,
        rowId,
        fields: await Promise.all(names.map((field) => fields.sync({ table, rowId, field }))),
        values: values.get(`${table}\u0000${rowId}`) ?? {},
      })),
    );
  }
}
