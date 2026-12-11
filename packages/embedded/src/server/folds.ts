/**
 * The reads a push makes of the application's rows on its stale snapshot, apart from the fold's
 * code ({@link Deployment}), and the size a held field's row takes beside the field
 * ({@link Hold}); the settle folds a row's fields (`settle.ts`, {@link Slice}).
 */
import {
  type GenericDataModel,
  type GenericDocument,
  type GenericQueryCtx,
  internalQueryGeneric,
  type RegisteredQuery,
} from "convex/server";
import { v } from "convex/values";

import type { Version } from "../component/chunked/version";
import { DocumentSize } from "../lib/size";
import type { Hold, Slice } from "../../../../docs/spec/fields/log.yaml";
import type { Room } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";
import type { Deployment } from "../../../../docs/engineering/size.yaml";

type Query = GenericQueryCtx<GenericDataModel>;

/** A version entry as the fold writes one, by its size: a counter and 8 random bytes in hex. */
const ENTRY: Version = { counter: 0, nonce: "0".repeat(16) };

export class Folds {
  /** {@link Stale}: the rows a record named, in one read ({@link Room}); under `standing`, only
   * each row's `_id`, for a caller that asks only whether it stands. */
  readonly rows: RegisteredQuery<
    "internal",
    { rows: { table: string; id: string }[]; standing?: true },
    Promise<{ rows: (GenericDocument | null)[]; at: bigint }>
  >;

  constructor() {
    this.rows = internalQueryGeneric({
      get args() {
        return {
          rows: v.array(v.object({ table: v.string(), id: v.string() })),
          standing: v.optional(v.literal(true)),
        };
      },
      handler: async (ctx: Query, { rows, standing }) => {
        const { databaseQueries, documentsRead } = await ctx.meta.getTransactionMetrics();
        const room = Math.max(1, Math.min(databaseQueries.remaining, documentsRead.remaining));
        return {
          rows: await Promise.all(
            rows.slice(0, room).map(async ({ table, id }) => {
              const held = ctx.db.normalizeId(table, id);
              const row = held === null ? null : await ctx.db.get(table, held);
              return row === null || standing !== true ? row : { _id: row._id };
            }),
          ),
          at: ctx.meta.getSnapshotTs(),
        };
      },
    });
  }

  /** The bytes of `row` beside its value of `name` once the fold writes it: every other field,
   * the field's key and its version entry, as Convex measures a document. */
  static rest(this: void, row: GenericDocument | null, name: string): number {
    if (row === null) return 0;
    const entries: unknown = row.embedded;
    return DocumentSize.value({
      ...row,
      [name]: "",
      embedded: {
        ...(typeof entries === "object" && entries !== null ? entries : {}),
        [name]: ENTRY,
      },
    });
  }
}
