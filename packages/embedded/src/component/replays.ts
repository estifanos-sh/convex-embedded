import { v, type Value } from "convex/values";

import { EmbeddedInvariantError, inadmissible } from "../lib/error";
import { DocumentSize } from "../lib/size";
import { Joins } from "./joins";
import { Revisions } from "./revision";
import { type Id, mutation, type MutationCtx, query, type QueryCtx } from "./server";
import type { Cut } from "./sequenced/cut";
import {
  type Checkpoint,
  checkpointValidator,
  Pending,
  type ReplayView,
  replayViewValidator,
  type Viewed,
} from "./viewed";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";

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
      viewed: Replays.#viewed(viewed, Replays.#decoded),
    }));
  }

  /** {@link Made}: the pending checkpoint of the lowest ordinal its keys name, which leaves the join. */
  async take(
    join: Id<"joins">,
    { key, place }: Pick<Pending, "key" | "place">,
  ): Promise<Checkpoint | null> {
    await Joins.live(this.db, join);
    const named = await this.db
      .query("joinCheckpoints")
      .withIndex("by_join_and_key", (q) => q.eq("join", join).eq("key", key))
      .first();
    const placed =
      place === undefined
        ? null
        : await this.db
            .query("joinCheckpoints")
            .withIndex("by_join_and_place", (q) => q.eq("join", join).eq("place", place))
            .first();
    const taken =
      named === null || (placed !== null && placed.ordinal < named.ordinal) ? placed : named;
    if (taken === null) return null;
    await this.db.delete(taken._id);
    return Replays.#checkpoint(taken.checkpoint, Replays.#decoded);
  }

  async hand(
    join: Id<"joins">,
    views: readonly ReplayView[],
    checkpoints: readonly Checkpoint[],
  ): Promise<void> {
    await Joins.live(this.db, join);
    let hosted = 0;
    const encoded = (value: Value): ArrayBuffer => {
      const encoding = Revisions.encoding(value);
      hosted += encoding.hosted;
      return encoding.bytes;
    };
    for (const view of views) {
      hosted = 0;
      const viewed = Replays.#viewed(view.viewed, encoded);
      await this.db.insert("joinViews", Replays.#fits(join, { join, ...view, viewed }, hosted));
    }
    for (const checkpoint of checkpoints) {
      const { key, place } = Pending.of(checkpoint);
      hosted = 0;
      const taken = Replays.#checkpoint(checkpoint, encoded);
      await this.db.insert(
        "joinCheckpoints",
        Replays.#fits(
          join,
          {
            join,
            ordinal: checkpoint.ordinal,
            key,
            ...(place === undefined ? {} : { place }),
            checkpoint: taken,
          },
          hosted,
        ),
      );
    }
  }

  /** {@link Join} */
  static #decoded(this: void, bytes: Value): Value {
    if (!(bytes instanceof ArrayBuffer))
      throw new EmbeddedInvariantError(
        "A join's view or checkpoint holds a value not as the store's encoding.",
      );
    return Revisions.decoded(bytes);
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

  static #fits<Row extends Record<string, unknown>>(
    this: void,
    join: Id<"joins">,
    row: Row,
    hosted: number,
  ): Row {
    const refused = DocumentSize.refusal(DocumentSize.measure(row, join.length) + hosted);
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

export const take = mutation({
  args: { id: v.id("joins"), key: v.string(), place: v.optional(v.string()) },
  returns: v.union(checkpointValidator, v.null()),
  handler: (ctx, { id, key, place }) => new Replays(ctx.db).take(id, { key, place }),
});

export const experimental_reuseContext = true;
