/**
 * What a keyed op does at its path (`keyed.ts`), and its bytes:
 *
 * ```text
 * edit = 0 value | 1 | 2 zig(difference) | 3 value | 4 value | 5
 *        -- assign, unset, count, add, remove, reach
 * ```
 *
 * `crates/sequence/src/chunk/keyed.rs` is the same.
 */
import type { Value } from "convex/values";

import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";

/** What an op does at its path. */
export type Edit =
  /** A plain key's or a cell's value. */
  | { readonly kind: "assign"; readonly value: Value }
  /** The key and everything under it. */
  | { readonly kind: "unset" }
  /** A count's difference. */
  | { readonly kind: "count"; readonly difference: number }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  /** A declared key written with its kind's empty value where the view had none. */
  | { readonly kind: "reach" };

const TAGS = ["assign", "unset", "count", "add", "remove", "reach"] as const;

/** An edit's codec, within a change (`op.ts`). */
export class Edits {
  static encode(this: void, out: Bytes, edit: Edit): void {
    out.u32(TAGS.indexOf(edit.kind));
    switch (edit.kind) {
      case "assign":
      case "add":
      case "remove":
        out.value(edit.value);
        break;
      case "count":
        out.i64(edit.difference);
        break;
      case "unset":
      case "reach":
    }
  }

  static decode(this: void, reader: Reader): Edit {
    const kind = TAGS[reader.tag(TAGS.length)] ?? "reach";
    switch (kind) {
      case "assign":
      case "add":
      case "remove":
        return { kind, value: reader.value() };
      case "count": {
        const difference = reader.i64();
        if (Math.abs(difference) >= 2 ** 53) reader.refuse("a count's difference within 2^53 - 1");
        return { kind, difference };
      }
      case "unset":
      case "reach":
        return { kind };
    }
  }
}
