import { v } from "convex/values";

import { inadmissible } from "../lib/error";
import { DocumentSize } from "../lib/size";
import { Joins } from "./joins";
import { type Id, mutation, type MutationCtx, query, type QueryCtx } from "./server";
import {
  type Checkpoint,
  checkpointValidator,
  type ReplayView,
  replayViewValidator,
} from "./viewed";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";

/** {@link Join} */
export class Replays {
  constructor(private readonly db: MutationCtx["db"]) {}

  static async views(
    this: void,
    db: QueryCtx["db"],
    join: Id<"joins">,
    table: string,
    rowId: string,
  ): Promise<ReplayView[]> {
    await Joins.live(db, join);
    return (
      await db
        .query("joinViews")
        .withIndex("by_join_and_row", (q) =>
          q.eq("join", join).eq("table", table).eq("rowId", rowId),
        )
        .collect()
    ).map(({ name, viewed }) => ({ table, rowId, name, viewed }));
  }

  static async checkpoint(
    this: void,
    db: QueryCtx["db"],
    join: Id<"joins">,
    ordinal: number,
  ): Promise<Checkpoint | null> {
    await Joins.live(db, join);
    const held = await db
      .query("joinCheckpoints")
      .withIndex("by_join_and_ordinal", (q) => q.eq("join", join).eq("ordinal", ordinal))
      .unique();
    return held?.checkpoint ?? null;
  }

  async hand(
    join: Id<"joins">,
    views: readonly ReplayView[],
    checkpoints: readonly Checkpoint[],
  ): Promise<void> {
    await Joins.live(this.db, join);
    for (const view of views)
      await this.db.insert("joinViews", Replays.#fits(join, { join, ...view }));
    for (const checkpoint of checkpoints)
      await this.db.insert(
        "joinCheckpoints",
        Replays.#fits(join, { join, ordinal: checkpoint.ordinal, checkpoint }),
      );
  }

  static #fits<Row extends Record<string, unknown>>(this: void, join: Id<"joins">, row: Row): Row {
    const refused = DocumentSize.refusal(DocumentSize.measure(row, join.length));
    if (refused !== undefined) throw inadmissible("limitExceeded", refused);
    return row;
  }
}

export const hand = mutation({
  args: {
    id: v.id("joins"),
    views: v.array(replayViewValidator),
    checkpoints: v.array(checkpointValidator),
  },
  returns: v.null(),
  handler: async (ctx, { id, views, checkpoints }) => {
    await new Replays(ctx.db).hand(id, views, checkpoints);
    return null;
  },
});

export const views = query({
  args: { id: v.id("joins"), table: v.string(), rowId: v.string() },
  returns: v.array(replayViewValidator),
  handler: (ctx, { id, table, rowId }) => Replays.views(ctx.db, id, table, rowId),
});

export const checkpoint = query({
  args: { id: v.id("joins"), ordinal: v.number() },
  returns: v.union(checkpointValidator, v.null()),
  handler: (ctx, { id, ordinal }) => Replays.checkpoint(ctx.db, id, ordinal),
});

export const experimental_reuseContext = true;
