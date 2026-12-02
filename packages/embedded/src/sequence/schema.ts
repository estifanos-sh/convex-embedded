/**
 * What a field declares: its root kind and, inside a map (a `doc`, a list item, a tree node), the
 * keys that hold nested kinds. Every other key of a map is plain, and a list whose items are plain
 * values (`e.list(v.id(...))`) holds `value` items, each its own identity.
 * `crates/sequence/src/schema.rs` is the same.
 */
import type { Value } from "convex/values";

import type { Path, Step } from "./op";
import { Values } from "./values";
import type { Unwritten } from "../../../../docs/spec/fields/kinds.yaml";
import type { Removed } from "../../../../docs/spec/fields/log.yaml";
import type { Assigned } from "../../../../docs/spec/fields/merge.yaml";

export type Kind =
  | { readonly kind: "text" }
  | { readonly kind: "rich" }
  | { readonly kind: "list"; readonly item: Kind }
  | { readonly kind: "tree"; readonly item: Kind }
  | { readonly kind: "map"; readonly fields: readonly (readonly [string, Kind])[] }
  | { readonly kind: "set" }
  | { readonly kind: "count" }
  | { readonly kind: "cell" }
  /** A plain value: a plain-value list's item, a slot `0x00 ‖ val(v)` in its list's leaf. */
  | { readonly kind: "value" };

const TAGS = {
  text: 0x01,
  rich: 0x02,
  list: 0x03,
  tree: 0x04,
  map: 0x05,
  set: 0x06,
  count: 0x07,
  cell: 0x08,
  value: 0x00,
} as const;

/** Convex refuses a field name opening `$`, so this key is no field's. */
const PRESENCE = "$presence";

export class Schema {
  /** The register of a field's presence: {@link Removed}. */
  static readonly presence: Path = [{ key: PRESENCE }];

  static present(path: Path): boolean {
    const [step] = path;
    return path.length === 1 && step !== undefined && "key" in step && step.key === PRESENCE;
  }

  /** The kind's role tag in the visible digest. */
  static tag(kind: Kind): number {
    return TAGS[kind.kind];
  }

  /** The kind a nested key of this map declares. */
  /** {@link Unwritten} */
  static empty(kind: Kind): Value | undefined {
    switch (kind.kind) {
      case "text":
        return "";
      case "rich":
        return { marks: [], text: "" };
      case "list":
      case "tree":
      case "set":
        return [];
      case "map":
        return {};
      case "count":
        return 0;
      case "cell":
      case "value":
        return undefined;
    }
  }

  static field(kind: Kind, key: string): Kind | undefined {
    return kind.kind === "map" ? kind.fields.find(([name]) => name === key)?.[1] : undefined;
  }

  /** The lists and trees `kind` declares, those its items declare among them. */
  static containers(kind: Kind): number {
    if (kind.kind === "list" || kind.kind === "tree") return 1 + Schema.containers(kind.item);
    if (kind.kind === "map")
      return kind.fields.reduce((sum, [, nested]) => sum + Schema.containers(nested), 0);
    return 0;
  }

  /** {@link Assigned}: whether `value` holds a list item or tree node without an `_id`, at any
   * depth, which its commit names. `crates/storage/src/fields/names.rs` (`Names::unnamed`) is the
   * same. */
  static unnamed(kind: Kind, value: Value | undefined): boolean {
    switch (kind.kind) {
      case "map": {
        const fields = Values.object(value);
        return (
          fields !== undefined &&
          kind.fields.some(([name, inner]) => Schema.unnamed(inner, fields[name]))
        );
      }
      case "list":
      case "tree":
        return (
          !Schema.plain(kind) &&
          Array.isArray(value) &&
          value.some(
            (item) => Values.get(item, "_id") === undefined || Schema.unnamed(kind.item, item),
          )
        );
      default:
        return false;
    }
  }

  /** An item's or node's kind. */
  static item(kind: Kind): Kind | undefined {
    return kind.kind === "list" || kind.kind === "tree" ? kind.item : undefined;
  }

  /** Whether `kind` is a list of plain values, each its own identity. */
  static plain(kind: Kind | undefined): boolean {
    return kind?.kind === "list" && kind.item.kind === "value";
  }

  /** The kind at `path` under `kind`. */
  static at(kind: Kind, path: readonly Step[]): Kind | undefined {
    if (Schema.present(path)) return { kind: "cell" };
    let at: Kind | undefined = kind;
    for (const step of path) {
      if (at === undefined) return undefined;
      at = "key" in step ? Schema.field(at, step.key) : Schema.item(at);
    }
    return at;
  }
}
