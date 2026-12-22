import { IndexRangeBuilderImpl } from "convex-js/index_range";
import { SearchFilterBuilderImpl } from "convex-js/search_filter";
import { filterBuilderImpl, serializeExpression } from "convex-js/filter";

import { Filter } from "../../src/client/filter";
import { Range } from "../../src/server/range";
import { Searched } from "../../src/server/searched";

/**
 * docs/spec/queries/pagination.yaml, Grown: a page's source is what convex-js's own builders built,
 * read from fields its exports do not type; each decoder answers exactly what the builder exports
 * or serializes, so a convex-js that renames them is red here, counted, before any read misreads.
 */
export class Builders {
  /** The bounds, filters and operators each decoder read, or why one did not read its builder. */
  static counted(this: void): { bounds: number; filters: number; tree: number } | string {
    const range = IndexRangeBuilderImpl.new().eq("a", 1).gte("b", { n: 1 });
    const bounds = Range.decode(range)?.bounds;
    const exported = JSON.stringify(range.export());
    if (bounds === undefined || JSON.stringify(bounds) !== exported)
      return `convex-js's range ${exported} decoded as ${JSON.stringify(bounds ?? null)}`;
    const search = SearchFilterBuilderImpl.new().search("body", "hi").eq("a", { n: 1 });
    const filters = Searched.decode(search);
    const listed = search.export();
    const spelled = Array.isArray(listed)
      ? JSON.stringify(listed.map(({ type, fieldPath, value }) => [type, fieldPath, value]))
      : undefined;
    if (filters === undefined || !Array.isArray(filters) || JSON.stringify(filters) !== spelled)
      return `convex-js's search ${JSON.stringify(listed)} decoded as ${JSON.stringify(filters ?? null)}`;
    const q = filterBuilderImpl;
    const expression = q.and(q.eq(q.field("a"), 1), q.not(q.lt(q.field("b"), 2)));
    const tree = Filter.decode(expression);
    const serialized = JSON.stringify(serializeExpression(expression));
    if (tree === undefined || JSON.stringify(tree) !== serialized)
      return `convex-js's filter ${serialized} decoded as ${JSON.stringify(tree ?? null)}`;
    return {
      bounds: bounds.length,
      filters: filters.length,
      tree: serialized.split('"$').length - 1,
    };
  }
}
