/** {@link Composed} */
import type { Value } from "convex/values";

import type { Path, Step } from "./op";
import { Values } from "./values";
import type { Unwritten, Composed } from "../../../../docs/spec/fields/kinds.yaml";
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

const PRESENCE = "$presence";

export class Schema {
  /** {@link Removed} */
  static readonly presence: Path = [{ key: PRESENCE }];

  static present(path: Path): boolean {
    const [step] = path;
    return path.length === 1 && step !== undefined && "key" in step && step.key === PRESENCE;
  }

  static tag(kind: Kind): number {
    return TAGS[kind.kind];
  }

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

  static containers(kind: Kind): number {
    if (kind.kind === "list" || kind.kind === "tree") return 1 + Schema.containers(kind.item);
    if (kind.kind === "map")
      return kind.fields.reduce((sum, [, nested]) => sum + Schema.containers(nested), 0);
    return 0;
  }

  /** {@link Assigned} */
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

  static item(kind: Kind): Kind | undefined {
    return kind.kind === "list" || kind.kind === "tree" ? kind.item : undefined;
  }

  static plain(kind: Kind | undefined): boolean {
    return kind?.kind === "list" && kind.item.kind === "value";
  }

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
