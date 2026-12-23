/** {@link Deployment}, {@link Hold}, {@link Slice} */
import {
  type GenericDataModel,
  type GenericDocument,
  type GenericQueryCtx,
  internalQueryGeneric,
  type RegisteredQuery,
} from "convex/server";
import { v } from "convex/values";

import type { Framed } from "../component/chunked/patched";
import type { Version } from "../component/chunked/version";
import { DocumentSize } from "../lib/size";
import { EMBEDDED, Embedded } from "../schema/embedded";
import type { Hold, Slice } from "../../../../docs/spec/fields/log.yaml";
import type { Ranged, Started } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";
import type { Deployment } from "../../../../docs/engineering/size.yaml";

type Query = GenericQueryCtx<GenericDataModel>;

const ENTRY: Version = { counter: 0, nonce: "0".repeat(16) };

export class Folds {
  /** {@link Stale}, {@link Started} */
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

  /** {@link Ranged} */
  static framed(
    this: void,
    row: GenericDocument,
    names: Iterable<string>,
  ): Pick<Framed, "base" | "versions"> & { readonly stored: ReadonlyMap<string, number> } {
    const framed: Record<string, unknown> = { ...row };
    const embedded = Embedded.decode(row);
    const entries: Record<string, unknown> = { ...embedded.versions };
    const stored = new Map<string, number>();
    for (const name of names) {
      const value: unknown = row[name];
      stored.set(name, value === undefined ? 0 : Folds.#size(name) + DocumentSize.value(value));
      delete framed[name];
      delete entries[name];
    }
    const kept = embedded.with(entries).value;
    const versioned = DocumentSize.value({ ...framed, [EMBEDDED]: { versions: {}, ...kept } });
    const base = embedded.shown === undefined ? DocumentSize.value(framed) : versioned;
    return { base, versions: versioned - base, stored };
  }

  static #size(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }

  static rest(this: void, row: GenericDocument | null, name: string): number {
    if (row === null) return 0;
    const embedded = Embedded.decode(row);
    return DocumentSize.value({
      ...row,
      [name]: "",
      [EMBEDDED]: embedded.with({ ...embedded.versions, [name]: ENTRY }).value ?? {},
    });
  }
}
