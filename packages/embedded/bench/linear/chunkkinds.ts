/**
 * The component gate's fields, one a kind lane 6's gate drives: a text, a rich text, a list of
 * objects, a tree, and a keyed map that nests a text beside its set (docs/spec/fields/kinds.yaml,
 * Composed).
 */
import type { Kind } from "../../src/sequence/schema";

export const KINDS = {
  text: { kind: "text" },
  rich: { kind: "rich" },
  list: { kind: "list", item: { kind: "map", fields: [] } },
  tree: { kind: "tree", item: { kind: "map", fields: [] } },
  keyed: {
    kind: "map",
    fields: [
      ["tags", { kind: "set" }],
      ["title", { kind: "text" }],
    ],
  },
} as const satisfies Record<string, Kind>;

export type Named = keyof typeof KINDS;

export const NAMES: readonly Named[] = ["text", "rich", "list", "tree", "keyed"];

export function decodeNamed(input: unknown): Named | undefined {
  return NAMES.find((name) => name === input);
}
