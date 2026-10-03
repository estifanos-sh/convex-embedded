import { ClockTrie, Context, Paths } from "../../merge/clock.js";
import type { Frame } from "../../merge/frame.js";
import type { Doc, QueryCtx } from "../server";
import { Admission } from "./admission.js";
import { Unanswerable, type Held, type History, storedFact } from "./history.js";
import { Nodes } from "./nodes.js";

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
 * row of every group its witnesses name, repeats, or references, and the cut of each group a
 * witness names — its base, which the context is rebuilt from, and each change, which the closure
 * law checks — one `contexts` row per distinct root. A group row carries what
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
  /** The stored context branches these rows read, and what judging may still need to load. */
  readonly nodes: Nodes;

  private constructor(
    epoch: string,
    lineage: string,
    heights: ReadonlyMap<string, bigint | undefined>,
    held: ReadonlyMap<string, Held | undefined | Unanswerable>,
    cuts: ReadonlyMap<string, Context | Unanswerable>,
    nodes: Nodes,
  ) {
    this.epoch = epoch;
    this.lineage = lineage;
    this.#heights = heights;
    this.#held = held;
    this.#cuts = cuts;
    this.nodes = nodes;
  }

  get paths(): Paths {
    return this.nodes.paths;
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
    for (const { group, witness } of frames) {
      read.add(group.id);
      for (const id of Admission.named(group)) if (!carried.has(id)) read.add(id);
      for (const id of witness.named) if (!carried.has(id)) placed.add(id);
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
    const nodes = new Nodes(ctx, field, new Paths());
    const cuts = await Rows.#heads(ctx, field, frames, heights, roots, nodes);
    return new Rows(String(field.epoch), lineage, heights, held, cuts, nodes);
  }

  /**
   * The cut of every group a witness names, read back by the summary its root's `contexts` row
   * files, once per root; then the branches judging each frame opens, loaded a level at a time:
   * the paths to its changes through its base's cut, and where each change's cut differs from it.
   * A group this update carries stands on the context its own placement resolves.
   */
  static async #heads(
    ctx: QueryCtx,
    field: Field,
    frames: readonly Frame[],
    heights: ReadonlyMap<string, bigint | undefined>,
    roots: ReadonlyMap<string, string | undefined>,
    nodes: Nodes,
  ): Promise<ReadonlyMap<string, Context | Unanswerable>> {
    // A frame the field already holds is judged as the group it holds, which places nothing new,
    // so its cut is the stored one, read like any other named group's.
    const carried = new Set(
      frames.flatMap(({ group }) => (heights.get(group.id) === undefined ? [group.id] : [])),
    );
    const cuts = new Map<string, Context | Unanswerable>();
    const byRoot = new Map<string, Context | undefined>();
    for (const { witness } of frames) {
      for (const id of witness.named) {
        if (carried.has(id) || cuts.has(id) || heights.get(id) === undefined) continue;
        const root = roots.get(id);
        if (root !== undefined && !byRoot.has(root)) {
          const row = await ctx.db
            .query("contexts")
            .withIndex("by_fieldid_and_epoch_and_root", (q) =>
              q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("root", root),
            )
            .unique();
          byRoot.set(
            root,
            row === null
              ? undefined
              : Context.of(ClockTrie.stored(new Uint8Array(row.trie), nodes.paths)),
          );
        }
        cuts.set(id, (root === undefined ? undefined : byRoot.get(root)) ?? new Unanswerable());
      }
    }
    for (const { witness } of frames) {
      const base = witness.baseId === undefined ? undefined : cuts.get(witness.baseId);
      const trie = base instanceof Context ? base.trie() : undefined;
      if (trie === undefined) continue;
      const actors = witness.changes.map(({ actor }) => actor);
      if (witness.base !== null) actors.push(witness.base.subarray(0, 16));
      await nodes.walks(trie, actors);
      for (const id of witness.named) {
        const cut = cuts.get(id);
        if (cut instanceof Context) await nodes.comparison(cut.trie(), trie);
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
