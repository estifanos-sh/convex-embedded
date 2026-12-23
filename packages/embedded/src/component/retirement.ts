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
  v.object({ kind: v.literal("asks"), root: v.string(), past: v.optional(v.string()) }),
  v.object({
    kind: v.literal("amends"),
    past: v.optional(v.object({ counter: v.number(), created: v.number() })),
  }),
  v.object({ kind: v.literal("denials"), past: v.optional(v.number()) }),
  v.object({ kind: v.literal("uploads"), past: v.optional(v.number()) }),
);
export type Release = Infer<typeof releaseValidator>;

/** {@link Retired} */
export class Retirement {
  readonly #walk: Walk;

  constructor(private readonly ctx: MutationCtx) {
    this.#walk = new Walk(ctx);
  }

  /** {@link Retired} */
  async step(writer: string, replica: string, at: Release): Promise<Release | undefined> {
    const { db } = this.ctx;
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
        "asks",
        async () => {
          const filed = await db
            .query("ancestry")
            .withIndex("by_hex", (q) => q.eq("hex", writer))
            .first();
          // docs/spec/sync/pages.yaml, Unreturned
          const heir = await db
            .query("heirs")
            .withIndex("by_writer", (q) => q.eq("writer", writer))
            .unique();
          const roots = [...new Set([filed?.root, heir?.root])].filter(
            (root) => root !== undefined,
          );
          const resumed = at.kind === "asks" ? roots.indexOf(at.root) : 0;
          for (const root of roots.slice(Math.max(0, resumed))) {
            const after = at.kind === "asks" && at.root === root ? at.past : undefined;
            const stopped = await walk.delete(
              "asks",
              walk.ranges("asks", "by_root_and_slot", [
                (q) =>
                  after === undefined ? q.eq("root", root) : q.eq("root", root).gt("slot", after),
              ]),
              ({ slot }): Release => ({ kind: "asks", root, past: slot }),
            );
            if (stopped !== undefined) return stopped;
          }
          if (heir !== null) await db.delete("heirs", heir._id);
          return undefined;
        },
      ],
      [
        "amends",
        async () => {
          const past = at.kind === "amends" ? at.past : undefined;
          return await walk.delete(
            "amends",
            walk.ranges(
              "amends",
              "by_writer_and_counter",
              Walk.past(["writer", writer], "counter", past && [past.counter, past.created]),
            ),
            (doc) => ({
              kind: "amends",
              past: { counter: doc.counter, created: doc._creationTime },
            }),
          );
        },
      ],
      [
        "denials",
        async () => {
          const past = at.kind === "denials" ? at.past : undefined;
          return await walk.delete(
            "denials",
            walk.ranges("denials", "by_writer", [
              (q) =>
                past === undefined
                  ? q.eq("writer", writer)
                  : q.eq("writer", writer).gt("_creationTime", past),
            ]),
            (doc) => ({ kind: "denials", past: doc._creationTime }),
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
