import {
  internalMutationGeneric,
  internalQueryGeneric,
  type GenericDataModel,
  type GenericDatabaseReader,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";
import { v } from "convex/values";

import type { Installation } from "./installation";
import { SearchCopy } from "./search";
import type { Exported } from "../../../../docs/spec/search/versions.yaml";

const versionArgs = {
  table: v.string(),
  id: v.string(),
  field: v.string(),
  text: v.string(),
  drop: v.optional(v.string()),
  replace: v.optional(v.string()),
};
const retireArgs = { table: v.string(), versions: v.array(v.string()) };
const hitsArgs = {
  table: v.string(),
  index: v.string(),
  field: v.string(),
  query: v.string(),
  filters: v.array(v.object({ field: v.string(), value: v.any() })),
  cursor: v.union(v.string(), v.null()),
  numItems: v.number(),
};

/**
 * The internal functions that keep a searched collaborative text's versions
 * ({@link Exported}), which `convex/embedded.ts` exports as `version`,
 * `retire` and `hits` beside the endpoints. The component's sequencer calls `version` through a
 * function handle in the placement that moves the text, so each version holds sequenced text and
 * lands in that transaction, and `retire` to delete versions it settles; a mutation's search reads
 * the versions through `hits`, on a stale view. Each version holds the search filters its row's
 * schema names (`Installation.filters`).
 */
export class Versions {
  /**
   * A version of a searched collaborative text: the text and the row's search filters as this
   * transaction reads them, and the version it settles deleted; or, with `replace`, the version
   * this transaction wrote rewritten so. A row deleted since takes no version.
   */
  readonly version: RegisteredMutation<"internal", typeof versionArgs, Promise<string | null>>;
  /** Searched collaborative texts' versions deleted. */
  readonly retire: RegisteredMutation<"internal", typeof retireArgs, Promise<null>>;
  /**
   * A page of the versions search `index` of `table` ranks for `query` over `field` with
   * `filters` held, and the snapshot it read: a mutation's search runs on a stale view of it.
   */
  readonly hits: RegisteredQuery<"internal", typeof hitsArgs, Promise<unknown>>;

  constructor(installation: Installation) {
    this.version = internalMutationGeneric({
      args: versionArgs,
      returns: v.union(v.string(), v.null()),
      handler: async (ctx, { table, id, field, text, drop, replace }) => {
        const versions = SearchCopy.table(table);
        const row = ctx.db.normalizeId(table, id);
        const current = row === null ? null : await ctx.db.get(table, row);
        if (row === null || current === null) return null;
        const settled = drop === undefined ? null : ctx.db.normalizeId(versions, drop);
        if (settled !== null && (await ctx.db.get(versions, settled)) !== null)
          await ctx.db.delete(versions, settled);
        const filters = Object.fromEntries(
          [...(installation.filters.get(table) ?? [])].flatMap((name) =>
            name in current ? [[name, current[name]]] : [],
          ),
        );
        const written = { ...filters, row, ts: ctx.db.vars.commitTs, [field]: text };
        const rewritten = replace === undefined ? null : ctx.db.normalizeId(versions, replace);
        if (rewritten === null) return await ctx.db.insert(versions, written);
        await ctx.db.replace(versions, rewritten, written);
        return rewritten;
      },
    });
    this.retire = internalMutationGeneric({
      args: retireArgs,
      returns: v.null(),
      handler: async (ctx, { table, versions }) => {
        const named = SearchCopy.table(table);
        for (const version of versions) {
          const at = ctx.db.normalizeId(named, version);
          if (at !== null && (await ctx.db.get(named, at)) !== null) await ctx.db.delete(named, at);
        }
        return null;
      },
    });
    this.hits = internalQueryGeneric({
      args: hitsArgs,
      handler: async (ctx, { table, index, field, query, filters, cursor, numItems }) => {
        const db: GenericDatabaseReader<GenericDataModel> = ctx.db;
        const page = await db
          .query(SearchCopy.table(table))
          .withSearchIndex(index, (q) =>
            filters.reduce(
              (held, filter) => held.eq(filter.field, filter.value),
              q.search(field, query),
            ),
          )
          .paginate({ cursor, numItems });
        return { snap: ctx.meta.getSnapshotTs(), ...page };
      },
    });
  }
}
