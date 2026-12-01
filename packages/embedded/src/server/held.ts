import type { Kind } from "../sequence/schema";
import type { Holds } from "../../../../docs/spec/fields/merge.yaml";

/**
 * A field kind a device holds as chunks ({@link Holds}). Apart from `Heads`, whose push-call
 * engine no replicated function's own module runs, so each module that only asks which fields are
 * held loads none of it.
 */
export class HeldKind {
  /** `kind` when the device holds a field of it as chunks. */
  static decode(this: void, kind: Kind | undefined): Kind | undefined {
    return kind !== undefined && HeldKind.#holds(kind) ? kind : undefined;
  }

  static #holds(this: void, kind: Kind): boolean {
    return kind.kind !== "cell" && kind.kind !== "value" && HeldKind.#keyed(kind);
  }

  /** Whether the held store takes every container of `kind`: a list's or a tree's item a plain
   * value or an object whose declared keys are counts, sets, cells and maps of those, which the
   * item holds as its own entries; a map's fields cells, values or such kinds; and no rich text. */
  static #keyed(this: void, kind: Kind): boolean {
    switch (kind.kind) {
      case "rich":
        return false;
      case "list":
      case "tree":
        return (
          kind.item.kind === "value" ||
          (kind.item.kind === "map" &&
            kind.item.fields.every(([, inner]) => HeldKind.#entries(inner)))
        );
      case "map":
        return kind.fields.every(([, inner]) => HeldKind.#keyed(inner));
      default:
        return true;
    }
  }

  /** Whether an item's declared key of `kind` is held among the item's own entries. */
  static #entries(this: void, kind: Kind): boolean {
    switch (kind.kind) {
      case "count":
      case "set":
      case "cell":
        return true;
      case "map":
        return kind.fields.every(([, inner]) => HeldKind.#entries(inner));
      default:
        return false;
    }
  }
}
