/**
 * Lists and their moves (architecture v2 §4.3, §4.4): an order tree of placements, each keyed by its
 * item's id (a first placement) or by the id its move minted (D11), and a view tree of items by id.
 * A retraction is a framed range, lazily tagged (`retractTag`) and materialized onto an item's first
 * placement as its `retracted` flag (§8.6). Wave 3 (`lists`) builds placement, retraction, moves,
 * fixups and view repairs; this module holds the forms and their bytes, which a tree's sibling lists
 * share (§4.5). `crates/sequence/src/v2/list.rs` is the same.
 */
import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Id } from "../id";
import { Codec } from "./codec";
import type { Interval, Range } from "./resolve";

export const PLACE = 0x04;
export const RETRACT = 0x05;
export const UNPLACE = 0x06;
export const MOVE = 0x07;

/** A list or tree edit as a record carries it. */
export type ListEdit =
  /** `0x04 opt(parent) opt(leftKey) opt(rightKey) count value*`: items minted in order. */
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly right: Id | undefined;
      readonly values: readonly Value[];
    }
  /** `0x05 range`: the placements rendering between its ends. */
  | { readonly kind: "retract"; readonly range: Range }
  /**
   * `0x07 item leaves opt(parent) opt(leftKey) opt(rightKey)`: its new placement's key is minted,
   * never written.
   */
  | {
      readonly kind: "move";
      readonly item: Id;
      readonly leaves: Id;
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly right: Id | undefined;
    };

/** A list or tree op as a canonical entry carries it. */
export type ListOp =
  /**
   * `0x04 opt(parent) opt(left) count (key opt(value))*`: right after `left`; an existing item's
   * placement carries its key and no value, its run naming the item.
   */
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly left: Id | undefined;
      readonly items: readonly (readonly [Id, Value | undefined])[];
    }
  /** `0x05 interval`: one head interval of a retraction. */
  | { readonly kind: "retract"; readonly interval: Interval }
  /** `0x06 target flags`: a placement taken out. */
  | {
      readonly kind: "unplace";
      readonly target: Id;
      readonly retract: boolean;
      readonly fixup: boolean;
    };

export class List {
  static writeEdit(this: void, edit: ListEdit, out: Bytes): void {
    switch (edit.kind) {
      case "place":
        out.byte(PLACE);
        Codec.optId(out, edit.parent);
        Codec.optId(out, edit.left);
        Codec.optId(out, edit.right);
        out.count(edit.values.length);
        for (const value of edit.values) out.value(value);
        return;
      case "retract":
        out.byte(RETRACT);
        Codec.range(out, edit.range);
        return;
      case "move":
        out.byte(MOVE);
        Codec.id(out, edit.item);
        Codec.id(out, edit.leaves);
        Codec.optId(out, edit.parent);
        Codec.optId(out, edit.left);
        Codec.optId(out, edit.right);
    }
  }

  static readEdit(this: void, tag: number, reader: Reader): ListEdit {
    switch (tag) {
      case PLACE: {
        const parent = Codec.readOptId(reader);
        const left = Codec.readOptId(reader);
        const right = Codec.readOptId(reader);
        const count = reader.count();
        const values: Value[] = [];
        for (let at = 0; at < count; at++) values.push(reader.value());
        return { kind: "place", parent, left, right, values };
      }
      case RETRACT:
        return { kind: "retract", range: Codec.readRange(reader) };
      default: {
        const item = Codec.readId(reader);
        const leaves = Codec.readId(reader);
        const parent = Codec.readOptId(reader);
        const left = Codec.readOptId(reader);
        return { kind: "move", item, leaves, parent, left, right: Codec.readOptId(reader) };
      }
    }
  }

  /** The ids it mints: a placed item each, and a move's new placement. */
  static minted(this: void, edit: ListEdit): number {
    switch (edit.kind) {
      case "place":
        return edit.values.length;
      case "move":
        return 1;
      case "retract":
        return 0;
    }
  }

  static writeOp(this: void, op: ListOp, out: Bytes): void {
    switch (op.kind) {
      case "place":
        out.byte(PLACE);
        Codec.optId(out, op.parent);
        Codec.optId(out, op.left);
        out.count(op.items.length);
        for (const [key, value] of op.items) {
          Codec.id(out, key);
          Codec.optValue(out, value);
        }
        return;
      case "retract":
        out.byte(RETRACT);
        Codec.interval(out, op.interval);
        return;
      case "unplace":
        out.byte(UNPLACE);
        Codec.id(out, op.target);
        out.byte((op.retract ? 1 : 0) | (op.fixup ? 2 : 0));
    }
  }

  static readOp(this: void, tag: number, reader: Reader): ListOp {
    switch (tag) {
      case PLACE: {
        const parent = Codec.readOptId(reader);
        const left = Codec.readOptId(reader);
        const count = reader.count();
        const items: (readonly [Id, Value | undefined])[] = [];
        for (let at = 0; at < count; at++) {
          const key = Codec.readId(reader);
          items.push([key, Codec.readOptValue(reader)]);
        }
        return { kind: "place", parent, left, items };
      }
      case RETRACT:
        return { kind: "retract", interval: Codec.readInterval(reader) };
      default: {
        const target = Codec.readId(reader);
        const flags = reader.byte();
        if (flags > 3) reader.refuse("unplace flags");
        return { kind: "unplace", target, retract: (flags & 1) === 1, fixup: (flags & 2) === 2 };
      }
    }
  }
}
