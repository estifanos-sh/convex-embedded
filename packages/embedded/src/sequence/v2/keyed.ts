/**
 * Map, set, count and cell (architecture v2 §4.6): a view tree only, one leaf a key, member or slot
 * (protocol §2.5's grammar), replaced and rehashed on its path. Their records and ops are the same
 * forms and mean the same on any `B`. Wave 3 (`trees-keyed`) builds placement and the nested doc
 * composition (§4.7) here. `crates/sequence/src/v2/keyed.rs` is the same.
 */
import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";

export const ASSIGN = 0x08;
export const UNSET = 0x09;
export const ADD = 0x0a;
export const REMOVE = 0x0b;
export const COUNT = 0x0c;
export const CELL = 0x0d;
export const CLEAR = 0x0e;

export type KeyedEdit =
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  /** A count's difference in a record; the count it reaches at the head in an op. */
  | { readonly kind: "count"; readonly value: number }
  | { readonly kind: "cell"; readonly value: Value }
  | { readonly kind: "clear" };

export class Keyed {
  static write(this: void, edit: KeyedEdit, out: Bytes): void {
    switch (edit.kind) {
      case "assign":
        out.byte(ASSIGN);
        out.str(edit.key);
        out.value(edit.value);
        return;
      case "unset":
        out.byte(UNSET);
        out.str(edit.key);
        return;
      case "add":
        out.byte(ADD);
        out.value(edit.value);
        return;
      case "remove":
        out.byte(REMOVE);
        out.value(edit.value);
        return;
      case "count":
        out.byte(COUNT);
        out.value(edit.value);
        return;
      case "cell":
        out.byte(CELL);
        out.value(edit.value);
        return;
      case "clear":
        out.byte(CLEAR);
    }
  }

  static read(this: void, tag: number, reader: Reader): KeyedEdit {
    switch (tag) {
      case ASSIGN: {
        const key = reader.str();
        return { kind: "assign", key, value: reader.value() };
      }
      case UNSET:
        return { kind: "unset", key: reader.str() };
      case ADD:
        return { kind: "add", value: reader.value() };
      case REMOVE:
        return { kind: "remove", value: reader.value() };
      case COUNT: {
        const value = reader.value();
        return typeof value === "number" ? { kind: "count", value } : reader.refuse("a count");
      }
      case CELL:
        return { kind: "cell", value: reader.value() };
      default:
        return { kind: "clear" };
    }
  }
}
