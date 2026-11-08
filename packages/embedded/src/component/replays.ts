import { convexToJson, type JSONValue, jsonToConvex, v, type Value } from "convex/values";

import { EmbeddedInvariantError, inadmissible } from "../lib/error";
import { DocumentSize } from "../lib/size";
import { Joins } from "./joins";
import { type Id, mutation, type MutationCtx, query, type QueryCtx } from "./server";
import type { Cut } from "./sequenced/cut";
import {
  type Checkpoint,
  checkpointValidator,
  type ReplayView,
  replayViewValidator,
  type Viewed,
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
    ).map(({ name, viewed }) => ({
      table,
      rowId,
      name,
      viewed: Replays.#viewed(viewed, Replays.#value),
    }));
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
    return held === null ? null : Replays.#checkpoint(held.checkpoint, Replays.#value);
  }

  async hand(
    join: Id<"joins">,
    views: readonly ReplayView[],
    checkpoints: readonly Checkpoint[],
  ): Promise<void> {
    await Joins.live(this.db, join);
    for (const view of views)
      await this.db.insert(
        "joinViews",
        Replays.#fits(join, { join, ...view, viewed: Replays.#viewed(view.viewed, Replays.#json) }),
      );
    for (const checkpoint of checkpoints)
      await this.db.insert(
        "joinCheckpoints",
        Replays.#fits(join, {
          join,
          ordinal: checkpoint.ordinal,
          checkpoint: Replays.#checkpoint(checkpoint, Replays.#json),
        }),
      );
  }

  /** {@link Join} */
  static #json(this: void, value: Value): Value {
    return JSON.stringify(convexToJson(value));
  }

  static #value(this: void, json: Value): Value {
    if (typeof json !== "string")
      throw new EmbeddedInvariantError(
        "A join's view or checkpoint holds a value not as its JSON.",
      );
    const parsed: JSONValue = JSON.parse(json);
    return jsonToConvex(parsed);
  }

  static #viewed(this: void, viewed: Viewed, each: (value: Value) => Value): Viewed {
    const { cuts, through } = viewed;
    return {
      ...viewed,
      cuts: cuts.map((cut) => Replays.#cut(cut, each)),
      ...(through === undefined ? {} : { through: through.map((cut) => Replays.#cut(cut, each)) }),
    };
  }

  static #cut(this: void, cut: Cut, each: (value: Value) => Value): Cut {
    switch (cut.kind) {
      case "text":
        return cut.marks === undefined
          ? cut
          : { ...cut, marks: cut.marks.map((mark) => ({ ...mark, value: each(mark.value) })) };
      case "key":
      case "value":
        return cut.value === undefined ? cut : { ...cut, value: each(cut.value) };
      case "member":
        return { ...cut, member: each(cut.member) };
      case "presence":
        return { ...cut, field: each(cut.field) };
    }
  }

  static #checkpoint(
    this: void,
    checkpoint: Checkpoint,
    each: (value: Value) => Value,
  ): Checkpoint {
    if (checkpoint.operation !== "restore") return checkpoint;
    const { value, data } = checkpoint.revision;
    return {
      ...checkpoint,
      revision: {
        ...checkpoint.revision,
        ...(value === undefined ? {} : { value: each(value) }),
        ...(data === undefined ? {} : { data: each(data) }),
      },
    };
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
