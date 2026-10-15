import type { Value } from "convex/values";

import { type Id, Writer } from "../../sequence/id";
import { type Canon, child, encodeEntry, type Op, type Path } from "../../sequence/op";
import { type Kind, Schema } from "../../sequence/schema";
import { markRuns, type State } from "../../sequence/state";
import { Values } from "../../sequence/values";

/**
 * A snapshot of a field of a kind other than text (§3.4): the canonical ops that build its visible
 * state, with its ids, from an empty field, in an order whose every op finds the ids it expects:
 * each container's items in order, a text's id-consecutive runs, then its marks, a tree's nodes
 * before their children, and an item's nested containers right after it. It discloses what
 * renders and nothing hidden: no retraction and no placement's order.
 */
export class Unfold {
  readonly ops: Canon[] = [];

  constructor(private readonly state: State) {
    this.#container([], state.kind);
  }

  /** An answer page of a snapshot at `seq`: its ops, as an entry of the deployment's. */
  static page(this: void, seq: number, ops: readonly Canon[]): Uint8Array {
    return encodeEntry({
      seq,
      writer: Writer.deployment(),
      counter: 0,
      headOf: undefined,
      root: new Uint8Array(32),
      ops,
      resolved: [],
    });
  }

  /** The bytes `op` takes in a page, about. */
  static size(this: void, op: Canon): number {
    return Unfold.page(0, [op]).length;
  }

  #put(path: Path, op: Op): void {
    this.ops.push({ path, op, fixup: false });
  }

  #container(path: Path, kind: Kind): void {
    const container = this.state.get(path);
    if (container === undefined) return;
    switch (container.kind) {
      case "text": {
        let rank = 0;
        let left: Id | undefined;
        let run: { first: Id; text: string; rank: number; left: Id | undefined } | undefined;
        const flush = () => {
          if (run !== undefined)
            this.#put(path, {
              kind: "insert",
              rank: run.rank,
              left: run.left,
              first: run.first,
              text: run.text,
            });
        };
        for (const char of container.chars) {
          if (run !== undefined && left?.precedes(char.id)) run.text += char.ch;
          else {
            flush();
            run = { first: char.id, text: char.ch, rank, left };
          }
          left = char.id;
          rank++;
        }
        flush();
        for (const [from, to, key, value] of markRuns(container.chars)) {
          const first = container.chars[from]?.id;
          const last = container.chars[to - 1]?.id;
          if (first !== undefined && last !== undefined)
            this.#put(path, { kind: "mark", rank: from, len: to - from, key, value, first, last });
        }
        return;
      }
      case "seq": {
        const item = Schema.item(kind);
        if (item === undefined) return;
        const seq = container.seq;
        const plain = Schema.plain(kind);
        const place = (parent: Id | undefined, seen: Set<string>): void => {
          let left: Id | undefined;
          let rank = 0;
          for (const atom of seq.list(parent)) {
            if (seen.has(atom.id.key)) continue;
            seen.add(atom.id.key);
            const at = child(path, { item: atom.id });
            const value: Value | undefined = plain
              ? (seq.values.get(atom.id.key) ?? null)
              : this.#plain(at, item);
            this.#put(path, { kind: "place", parent, rank, left, items: [[atom.id, value]] });
            left = atom.id;
            rank++;
            if (!plain) this.#nested(at, item);
            if (kind.kind === "tree") place(atom.id, seen);
          }
        };
        place(undefined, new Set());
        return;
      }
      case "map":
        for (const [key, value] of container.fields)
          this.#put(path, { kind: "assign", key, value });
        this.#nested(path, kind);
        return;
      case "set":
        for (const member of [...container.members.values()].sort((a, b) =>
          Values.bytes(a.key, b.key),
        ))
          this.#put(path, { kind: "add", value: member.value });
        return;
      case "count":
        if (container.value !== 0) this.#put(path, { kind: "count", value: container.value });
        return;
      case "cell":
        if (container.value !== undefined)
          this.#put(path, { kind: "cell", value: container.value });
        return;
    }
  }

  /** The nested containers a map declares, each at its key. */
  #nested(path: Path, kind: Kind): void {
    if (kind.kind !== "map") return;
    for (const [key, nested] of kind.fields) this.#container(child(path, { key }), nested);
  }

  /** An item's plain fields: what its placement carries. */
  #plain(path: Path, kind: Kind): Value {
    const container = this.state.get(path);
    const out: { [key: string]: Value } = {};
    if (container?.kind === "map" && kind.kind === "map")
      for (const [key, value] of container.fields) out[key] = value;
    return out;
  }
}
