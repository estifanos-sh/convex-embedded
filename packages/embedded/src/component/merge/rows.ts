import { Closure, Context, Paths } from "../../merge/clock.js";
import type { Frame } from "../../merge/frame.js";
import type { Doc, QueryCtx } from "../server";
import { Admission } from "./admission.js";
import { Unanswerable, type Held, type History, storedFact } from "./history.js";

type Field = Doc<"fields">;

/** A group row's own facts, or `undefined` for a row written before rows carried them. */
const known = (row: Doc<"groups">): Held | undefined => {
  if (row.operations === undefined || row.digest === undefined) return undefined;
  const operations = row.operations.map((operation) => storedFact(operation));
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
 * row of every group its contexts stand on, repeats, or references, and the cut of each head the
 * closure law joins — heads only, one `contexts` row per distinct root. A group row carries what
 * admission reads of its operations, so no effect payload is read. What the rows cannot answer — a
 * row without those facts or without a root — throws {@link Unanswerable}, and the caller judges
 * on the folded field, which holds every frame and answers everything.
 */
export class Rows implements History {
  readonly epoch: string;
  readonly lineage: string;
  readonly #heights: ReadonlyMap<string, bigint | undefined>;
  readonly #held: ReadonlyMap<string, Held | undefined | Unanswerable>;
  readonly #cuts: ReadonlyMap<string, Context | Unanswerable>;
  readonly paths = new Paths();

  private constructor(
    epoch: string,
    lineage: string,
    heights: ReadonlyMap<string, bigint | undefined>,
    held: ReadonlyMap<string, Held | undefined | Unanswerable>,
    cuts: ReadonlyMap<string, Context | Unanswerable>,
  ) {
    this.epoch = epoch;
    this.lineage = lineage;
    this.#heights = heights;
    this.#held = held;
    this.#cuts = cuts;
  }

  static async open(
    ctx: QueryCtx,
    field: Field,
    lineage: string,
    frames: readonly Frame[],
  ): Promise<Rows> {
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
    const roots = new Map<string, string | undefined>();
    const held = new Map<string, Held | undefined | Unanswerable>();
    await Promise.all([
      ...[...placed].map(async (id) => {
        const found = await row(id);
        heights.set(id, found?.height);
        roots.set(id, found?.root);
      }),
      ...[...read].map(async (id) => {
        const found = await row(id);
        heights.set(id, found?.height);
        roots.set(id, found?.root);
        if (found === null) {
          held.set(id, undefined);
          return;
        }
        held.set(id, known(found) ?? new Unanswerable());
      }),
    ]);
    const cuts = await Rows.#heads(ctx, field, frames, heights, roots);
    return new Rows(String(field.epoch), lineage, heights, held, cuts);
  }

  /**
   * The cut of every head the closure law joins for these frames, fetched as the check reaches
   * it. A group this update carries stands on its own frame's context; a placed group's is the
   * `contexts` row of its root, read once per root.
   */
  static async #heads(
    ctx: QueryCtx,
    field: Field,
    frames: readonly Frame[],
    heights: ReadonlyMap<string, bigint | undefined>,
    roots: ReadonlyMap<string, string | undefined>,
  ): Promise<ReadonlyMap<string, Context | Unanswerable>> {
    // A frame the field already holds is judged as the group it holds, which places nothing new,
    // so its cut is the stored one, fetched like any other head's.
    const carried = new Map(
      frames.flatMap(({ group, context }): [string, Context][] =>
        heights.get(group.id) === undefined ? [[group.id, context]] : [],
      ),
    );
    const cuts = new Map<string, Context | Unanswerable>();
    const byRoot = new Map<string, Context | undefined>();
    const cutOf = (id: string) => {
      const cut = carried.get(id) ?? cuts.get(id);
      return cut instanceof Unanswerable ? undefined : cut;
    };
    for (const { context } of frames) {
      if (context.groupIds.some((id) => !carried.has(id) && heights.get(id) === undefined)) {
        continue;
      }
      const closure = new Closure(context);
      for (let step = closure.advance(cutOf); typeof step === "object";) {
        const root = roots.get(step.needs);
        let cut: Context | undefined;
        if (root !== undefined) {
          if (!byRoot.has(root)) {
            const row = await ctx.db
              .query("contexts")
              .withIndex("by_fieldid_and_epoch_and_root", (q) =>
                q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("root", root),
              )
              .unique();
            byRoot.set(root, row === null ? undefined : Context.decode(new Uint8Array(row.leaves)));
          }
          cut = byRoot.get(root);
        }
        if (cut === undefined) {
          cuts.set(step.needs, new Unanswerable());
          break;
        }
        cuts.set(step.needs, cut);
        step = closure.advance(cutOf);
      }
    }
    return cuts;
  }

  held(groupId: string): Held | undefined {
    const held = this.#held.get(groupId);
    if (held instanceof Unanswerable) throw held;
    return held;
  }

  height(groupId: string): bigint | undefined {
    return this.#heights.get(groupId);
  }

  cut(groupId: string): Context | undefined {
    const cut = this.#cuts.get(groupId);
    if (cut instanceof Unanswerable) throw cut;
    return cut;
  }
}
