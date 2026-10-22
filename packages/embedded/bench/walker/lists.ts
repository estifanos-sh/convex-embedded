/**
 * The quadratics audit's list and set items on the TypeScript side, as
 * `crates/bench/src/scale/engine.rs` runs them in Rust:
 *
 * - `sweeps` (Q6): a tree of `n` nodes each holding a child, one of them another writer's holding
 *   its override, and the passes a pin's advance and a retention pass run over it (`drops`,
 *   `frames`, `tombstones`, `expire`, `purge`), counted in the order reads summed over every
 *   sibling list and the elements stepped (`Stepped`): flat, as they visit the lists holding
 *   anything.
 * - `settle` (Q9): a record moving `k` items of a list of plain values, each moved since by another
 *   writer or retracted since, counted the same way: linear in `k`.
 * - `members` (Q8): one more member written to a set of `n`, counted in the values the write law
 *   decodes: none, as it walks the held leaves' keys.
 */
import type { Value } from "convex/values";

import { Diff } from "../../src/sequence/diff";
import { Id, Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { Field } from "../../src/sequence/v2/field";
import { Members } from "../../src/sequence/v2/keyed";
import { Mint } from "../../src/sequence/v2/mint";
import { Edit, type ListEdit } from "../../src/sequence/v2/ops";
import { Tag } from "../../src/sequence/v2/tag";
import { Op } from "../../src/sequence/v2/ops";
import { Stepped } from "./stepped";

const typist = Writer.replica("costs typist");
const other = Writer.replica("costs other");
const id = (clock: number): Id => new Id(typist, clock);

/** `edit` placed as `writer`'s record at `seq` on base `base`, its ids minted from `clock`. */
function placed(
  field: Field,
  writer: Writer,
  base: number,
  seq: number,
  clock: number,
  edits: readonly ListEdit[],
): void {
  field.place(
    edits.map((edit) => new Edit([], { kind: "list", edit })),
    { writer, base, pin: base, seq, own: true, names: true },
    new Mint(writer, clock),
  );
}

/** The order reads every sibling list of the field's list has taken so far. */
function reads(field: Field): number {
  let out = 0;
  for (const sibling of field.list([]).siblings()) out += sibling.order.reads;
  return out;
}

export class ListCost {
  /** Order reads and elements stepped by the retention passes over a tree of `n` nodes. */
  static sweeps(this: void, n: number): number {
    const node: Value = {};
    const kind: Kind = { kind: "tree", item: { kind: "map", fields: [] } };
    const field = new Field(kind);
    let last: Id | undefined;
    for (let at = 0; at < n; at++) {
      const [parent, child] = [2 * at, 2 * at + 1];
      placed(field, typist, parent, parent + 1, parent, [
        { kind: "place", parent: undefined, left: last, values: [node] },
      ]);
      placed(field, typist, child, child + 1, child, [
        { kind: "place", parent: id(parent), left: undefined, values: [node] },
      ]);
      last = id(parent);
    }
    const end = id(2 * n - 2);
    placed(field, typist, 2 * n, 2 * n + 1, 2 * n, [
      { kind: "retract", range: { first: end, last: end, frame: 0 } },
    ]);
    const seq = 2 * n + 2;
    placed(field, other, 2 * n - 1, seq, 0, [
      { kind: "place", parent: undefined, left: end, values: [node] },
    ]);
    if (field.frames()[0].length !== 1) throw new RangeError("the tree holds no one override");
    const before = reads(field);
    const stepped = Stepped.count(() => {
      field.drops(seq, seq);
      field.frames();
      field.tombstones();
      field.expire(other, seq);
      field.purge(seq);
    });
    if (field.frames()[0].length !== 0) throw new RangeError("the expiry left the override");
    return stepped + reads(field) - before;
  }

  /**
   * A list of `k + 1` plain values, its first `k` items each moved since its record's base by
   * another writer (`moved`) or retracted, then the record moving every one of them to the start.
   */
  static #settle(k: number, moved: boolean): number {
    const field = new Field({ kind: "list", item: { kind: "value" } });
    const values: Value[] = [];
    for (let at = 0; at <= k; at++) values.push(BigInt(at));
    placed(field, typist, 0, 1, 0, [{ kind: "place", parent: undefined, left: undefined, values }]);
    const every = (left: Id | undefined): ListEdit[] => {
      const out: ListEdit[] = [];
      for (let at = 0; at < k; at++)
        out.push({
          kind: "move",
          item: id(at),
          leaves: id(at),
          parent: undefined,
          left,
          value: undefined,
        });
      return out;
    };
    if (moved) placed(field, other, 1, 2, 0, every(id(k)));
    else
      placed(field, typist, 1, 2, k + 1, [
        { kind: "retract", range: { first: id(0), last: id(k - 1), frame: 0 } },
      ]);
    const edits = every(undefined);
    const before = reads(field);
    const stepped = Stepped.count(() => placed(field, typist, 1, 3, k + 1, edits));
    return stepped + reads(field) - before;
  }

  /** Both of `#settle`'s records at `k`, summed. */
  static settle(this: void, k: number): number {
    return ListCost.#settle(k, true) + ListCost.#settle(k, false);
  }

  /** The values decoded by the edits one more member authors against a set of `n` strings. */
  static members(this: void, n: number): number {
    const field = new Field({ kind: "set" });
    const written: Value[] = [];
    for (let at = 0; at < n; at++) {
      const value = `member ${at}`;
      field.apply(
        new Op([], { kind: "keyed", op: { kind: "add", value } }),
        new Tag(at + 1, 0),
        undefined,
      );
      written.push(value);
    }
    written.push("another");
    const member = Members.member;
    let decoded = 0;
    Members.member = (leaf) => {
      decoded += 1;
      return member(leaf);
    };
    try {
      const edits = Diff.edits(field, written, typist, 1 << 20);
      if (edits.length !== 1) throw new RangeError(`the write authors ${edits.length} edits`);
    } finally {
      Members.member = member;
    }
    return decoded;
  }
}
