import { type Infer, v } from "convex/values";

import { revisionValidator } from "../contract/revision";
import { Minted } from "../lib/minted";
import { cutValidator } from "./sequenced/cut";
import type { Framed, Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Inserted, Made } from "../../../../docs/spec/mutations/revisions.yaml";

/** {@link Framed} */
export const frameValidator = () => v.array(v.object({ function: v.string(), index: v.number() }));
export type Frame = Infer<ReturnType<typeof frameValidator>>;

/** {@link Seated} */
export const checkpointValidator = () =>
  v.union(
    v.object({
      ordinal: v.number(),
      frame: frameValidator(),
      operation: v.union(v.literal("create"), v.literal("retain")),
      table: v.string(),
      rowId: v.string(),
      insert: v.optional(v.number()),
    }),
    // docs/spec/mutations/revisions.yaml, Replayed
    v.object({
      ordinal: v.number(),
      frame: frameValidator(),
      operation: v.literal("restore"),
      table: v.string(),
      rowId: v.string(),
      revision: revisionValidator,
    }),
  );
export type Checkpoint = Infer<ReturnType<typeof checkpointValidator>>;

export type Sought = {
  operation: Checkpoint["operation"];
  table: string;
  rowId: string;
  place?: number;
  revId?: string;
};

/** {@link Made}, {@link Inserted} */
export class Locator {
  readonly key: string;
  readonly place: string | undefined;

  constructor({ operation, table, rowId, place, revId }: Sought) {
    this.key = JSON.stringify([operation, table, rowId, operation === "restore" ? revId : null]);
    this.place =
      operation === "restore" || place === undefined
        ? undefined
        : JSON.stringify([operation, table, place]);
  }

  static of(this: void, checkpoint: Checkpoint): Locator {
    const { operation, table, rowId } = checkpoint;
    if (operation === "restore")
      return new Locator({ operation, table, rowId, revId: checkpoint.revision.revId });
    const { insert } = checkpoint;
    return new Locator({
      operation,
      table,
      rowId,
      ...(insert !== undefined && Minted.owner(rowId) === table ? { place: insert } : {}),
    });
  }
}

export const viewedValidator = () =>
  v.object({
    field: v.string(),
    started: v.boolean(),
    cuts: v.array(cutValidator()),
    through: v.optional(v.array(cutValidator())),
    below: v.boolean(),
    chained: v.optional(v.literal(true)),
  });
export type Viewed = Infer<ReturnType<typeof viewedValidator>>;
