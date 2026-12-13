import type { Kind } from "../sequence/schema";
import type { Holds } from "../../../../docs/spec/fields/merge.yaml";

/** {@link Holds} */
export class HeldKind {
  static decode(this: void, kind: Kind | undefined): Kind | undefined {
    return kind !== undefined && HeldKind.#holds(kind) ? kind : undefined;
  }

  static #holds(this: void, kind: Kind): boolean {
    return kind.kind !== "cell" && kind.kind !== "value" && HeldKind.#keyed(kind);
  }

  static #keyed(this: void, kind: Kind): boolean {
    switch (kind.kind) {
      case "list":
      case "tree":
        return (
          kind.item.kind === "value" ||
          (kind.item.kind === "map" &&
            kind.item.fields.every(
              ([, inner]) =>
                HeldKind.#entries(inner) || inner.kind === "text" || inner.kind === "rich",
            ))
        );
      case "map":
        return kind.fields.every(([, inner]) => HeldKind.#keyed(inner));
      default:
        return true;
    }
  }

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
