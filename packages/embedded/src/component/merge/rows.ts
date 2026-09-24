import type { Frame } from "../../merge/frame.js";
import type { Doc, QueryCtx } from "../server";
import { Admission } from "./admission.js";
import { Fact, Unanswerable, type Held, type History } from "./history.js";

type Field = Doc<"fields">;

/** A group row's own facts, or `undefined` for a row written before rows carried them. */
const known = (row: Doc<"groups">): Held | undefined => {
  if (row.operations === undefined || row.digest === undefined) return undefined;
  const operations = row.operations.map((operation) => Fact.decode(operation));
  const facts = operations.flatMap((fact) => (fact === undefined ? [] : [fact]));
  if (facts.length !== operations.length) return undefined;
  const split = row.groupId.lastIndexOf(":");
  return {
    known: {
      id: row.groupId,
      actorId: row.groupId.slice(0, split),
      counter: row.groupId.slice(split + 1),
      operations: facts,
      digest: row.digest,
    },
    withheld: false,
  };
};

/**
 * The part of a field's history one update names, read row by row before it is judged: the group
 * row of every group its contexts stand on, repeats, or references. A group row carries what
 * admission reads of its operations, so no effect payload is read. A row that predates those facts
 * throws {@link Unanswerable}, and the caller folds the field.
 */
export class Rows implements History {
  readonly epoch: string;
  readonly #heights: ReadonlyMap<string, bigint | undefined>;
  readonly #held: ReadonlyMap<string, Held | undefined | Unanswerable>;

  private constructor(
    epoch: string,
    heights: ReadonlyMap<string, bigint | undefined>,
    held: ReadonlyMap<string, Held | undefined | Unanswerable>,
  ) {
    this.epoch = epoch;
    this.#heights = heights;
    this.#held = held;
  }

  static async open(ctx: QueryCtx, field: Field, frames: readonly Frame[]): Promise<Rows> {
    const carried = new Set(frames.map(({ group }) => group.id));
    const read = new Set<string>();
    const placed = new Set<string>();
    for (const { group, context } of frames) {
      read.add(group.id);
      for (const id of Admission.named(group)) if (!carried.has(id)) read.add(id);
      for (const id of context.groupIds) if (!carried.has(id)) placed.add(id);
    }
    const row = (groupId: string) =>
      ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
          q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("groupId", groupId),
        )
        .unique();
    const heights = new Map<string, bigint | undefined>();
    const held = new Map<string, Held | undefined | Unanswerable>();
    await Promise.all([
      ...[...placed].map(async (id) => {
        heights.set(id, (await row(id))?.height);
      }),
      ...[...read].map(async (id) => {
        const found = await row(id);
        heights.set(id, found?.height);
        if (found === null) {
          held.set(id, undefined);
          return;
        }
        held.set(id, known(found) ?? new Unanswerable());
      }),
    ]);
    return new Rows(String(field.epoch), heights, held);
  }

  held(groupId: string): Held | undefined {
    const held = this.#held.get(groupId);
    if (held instanceof Unanswerable) throw held;
    return held;
  }

  height(groupId: string): bigint | undefined {
    return this.#heights.get(groupId);
  }
}
