import { type GenericValidator, type Infer, v } from "convex/values";

import { Roots, rootedValidator } from "./roots";
import { Lineage, lineagedValidator } from "./sequenced/lineage";
import { query, type QueryCtx } from "./server";
import type { Priced } from "../../../../docs/spec/sync/pages.yaml";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Carried } from "../../../../docs/spec/fields/lineage.yaml";

export const experimental_reuseContext = true;

/** {@link Priced} */
const listed = <Row extends GenericValidator, Answer extends GenericValidator>(
  row: () => Row,
  answer: () => Answer,
  answered: (db: QueryCtx["db"], rows: Infer<Row>[]) => Promise<Infer<Answer>[]>,
) =>
  query({
    get args() {
      return { rows: v.array(row()) };
    },
    get returns() {
      return v.array(answer());
    },
    handler: async (ctx, { rows }) => await answered(ctx.db, rows),
  });

/** {@link Carried}, {@link Priced} */
export const lineages = listed(
  () => v.object({ table: v.string(), id: v.string() }),
  () => v.string(),
  async (db, rows) => await new Lineage(db).of(rows),
);

/** {@link Priced} */
export const named = listed(
  lineagedValidator,
  () => v.union(v.string(), v.null()),
  async (db, rows) => await new Lineage(db).hosted(rows),
);

/** {@link Rooted}, {@link Priced} */
export const rooted = listed(
  () => v.object({ table: v.string(), row: v.string() }),
  rootedValidator,
  async (db, rows) => await new Roots(db).of(rows),
);
