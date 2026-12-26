import { type Infer, v } from "convex/values";

import type { MutationCtx } from "./server";
import { Walk } from "./walk";
import { Receipts } from "./sequenced/receipts";
import type { Retired } from "../../../../docs/spec/sync/retention.yaml";

/** {@link Retired} */
export const releaseValidator = v.union(
  v.object({
    kind: v.literal("claimed"),
    past: v.optional(v.object({ at: v.number(), created: v.number() })),
  }),
  v.object({
    kind: v.literal("passed"),
    past: v.optional(
      v.object({ table: v.string(), rowId: v.string(), cell: v.string(), created: v.number() }),
    ),
  }),
  v.object({
    kind: v.literal("receipts"),
    past: v.optional(
      v.object({
        through: v.optional(v.number()),
        from: v.optional(v.number()),
        created: v.number(),
      }),
    ),
  }),
  v.object({ kind: v.literal("uploads"), past: v.optional(v.number()) }),
);
export type Release = Infer<typeof releaseValidator>;

/** {@link Retired} */
export class Retirement {
  readonly #walk: Walk;

  constructor(ctx: MutationCtx) {
    this.#walk = new Walk(ctx);
  }

  /** {@link Retired} */
  async step(writer: string, replica: string, at: Release): Promise<Release | undefined> {
    const walk = this.#walk;
    const ranges: readonly [Release["kind"], () => Promise<Release | undefined>][] = [
      [
        "claimed",
        async () => {
          const past = at.kind === "claimed" ? at.past : undefined;
          return await walk.delete(
            "claims",
            walk.ranges(
              "claims",
              "by_claimed",
              Walk.past(["claimed", writer], "at", past && [past.at, past.created]),
            ),
            (row) => ({ kind: "claimed", past: { at: row.at, created: row._creationTime } }),
          );
        },
      ],
      [
        "passed",
        async () => {
          const past = at.kind === "passed" ? at.past : undefined;
          return await walk.delete(
            "claims",
            walk.ranges("claims", "by_state_and_writer", [
              past &&
                ((q) =>
                  q
                    .eq("state", "passed")
                    .eq("writer", writer)
                    .eq("table", past.table)
                    .eq("rowId", past.rowId)
                    .eq("cell", past.cell)
                    .gt("_creationTime", past.created)),
              past &&
                ((q) =>
                  q
                    .eq("state", "passed")
                    .eq("writer", writer)
                    .eq("table", past.table)
                    .eq("rowId", past.rowId)
                    .gt("cell", past.cell)),
              past &&
                ((q) =>
                  q
                    .eq("state", "passed")
                    .eq("writer", writer)
                    .eq("table", past.table)
                    .gt("rowId", past.rowId)),
              (q) =>
                past
                  ? q.eq("state", "passed").eq("writer", writer).gt("table", past.table)
                  : q.eq("state", "passed").eq("writer", writer),
            ]),
            ({ table, rowId, cell, _creationTime: created }) => ({
              kind: "passed",
              past: { table, rowId, cell, created },
            }),
          );
        },
      ],
      [
        "receipts",
        async () => {
          const past = at.kind === "receipts" ? at.past : undefined;
          return await walk.delete(
            "receipts",
            Receipts.batches(walk, writer, past, (q) =>
              past ? q.eq("writer", writer).gt("through", past.through) : q.eq("writer", writer),
            ),
            (doc) => {
              const { through, from } = "entries" in doc ? doc : {};
              return {
                kind: "receipts",
                past: {
                  ...(through === undefined ? {} : { through }),
                  ...(from === undefined ? {} : { from }),
                  created: doc._creationTime,
                },
              };
            },
          );
        },
      ],
      [
        "uploads",
        async () => {
          const past = at.kind === "uploads" ? at.past : undefined;
          return await walk.delete(
            "uploads",
            walk.ranges("uploads", "by_replicaid_and_status", [
              (q) => {
                const reserved = q.eq("replicaId", replica).eq("status.kind", "reserved");
                return past === undefined ? reserved : reserved.gt("_creationTime", past);
              },
            ]),
            (doc) => ({ kind: "uploads", past: doc._creationTime }),
          );
        },
      ],
    ];
    for (const [, range] of ranges.slice(ranges.findIndex(([kind]) => kind === at.kind))) {
      const stopped = await range();
      if (stopped !== undefined) return stopped;
    }
    return undefined;
  }
}
