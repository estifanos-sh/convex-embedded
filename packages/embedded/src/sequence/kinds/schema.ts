/**
 * What a field declares: its root kind and, inside a map (a `doc`, a list item, a tree node), the
 * keys that hold nested kinds. Every other key of a map is plain. `crates/sequence/src/schema.rs` is
 * the same.
 */
import type { Step } from "./op";

export type Kind =
  | { readonly kind: "text" }
  | { readonly kind: "rich" }
  | { readonly kind: "list"; readonly item: Kind }
  | { readonly kind: "tree"; readonly item: Kind }
  | { readonly kind: "map"; readonly fields: readonly (readonly [string, Kind])[] }
  | { readonly kind: "set" }
  | { readonly kind: "count" }
  | { readonly kind: "cell" };

const TAGS = {
  text: 0x01,
  rich: 0x02,
  list: 0x03,
  tree: 0x04,
  map: 0x05,
  set: 0x06,
  count: 0x07,
  cell: 0x08,
} as const;

export class Schema {
  /** The kind's role tag in the digest (protocol §2.5). */
  static tag(kind: Kind): number {
    return TAGS[kind.kind];
  }

  /** The kind a nested key of this map declares. */
  static field(kind: Kind, key: string): Kind | undefined {
    return kind.kind === "map" ? kind.fields.find(([name]) => name === key)?.[1] : undefined;
  }

  /** An item's or node's kind. */
  static item(kind: Kind): Kind | undefined {
    return kind.kind === "list" || kind.kind === "tree" ? kind.item : undefined;
  }

  /** The kind at `path` under `kind`. */
  static at(kind: Kind, path: readonly Step[]): Kind | undefined {
    let at: Kind | undefined = kind;
    for (const step of path) {
      if (at === undefined) return undefined;
      at = "key" in step ? Schema.field(at, step.key) : Schema.item(at);
    }
    return at;
  }

  /** The schemas the harness drives, by name. */
  static named(name: string): Kind | undefined {
    const rich: Kind = { kind: "rich" };
    switch (name) {
      case "text":
        return { kind: "text" };
      case "rich":
        return rich;
      case "list":
        return { kind: "list", item: { kind: "map", fields: [["n", { kind: "count" }]] } };
      case "tree":
      case "cycle":
        return { kind: "tree", item: { kind: "map", fields: [] } };
      case "map":
        return {
          kind: "map",
          fields: [
            ["tags", { kind: "set" }],
            ["score", { kind: "count" }],
          ],
        };
      case "set":
        return { kind: "set" };
      case "count":
        return { kind: "count" };
      case "cell":
        return { kind: "cell" };
      case "doc":
        return {
          kind: "map",
          fields: [
            ["title", rich],
            ["blocks", { kind: "tree", item: { kind: "map", fields: [["content", rich]] } }],
          ],
        };
      default:
        return undefined;
    }
  }
}
