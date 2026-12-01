/**
 * The growth sweep's items axis for a list and a tree whose items declare a collaborative kind:
 * each item holds its declared keys as its own entries in the chunked field
 * (docs/spec/fields/merge.yaml, Holds). The item's `v`, which the model holds as the last
 * committed write's, is declared a cell, so every write of it is a keyed op naming the item, run
 * through the same histories as the plain list and tree (`system.ts`).
 */
import type { Kind as Shape } from "../../src/sequence/schema";
import type { Kind } from "./model";

const ITEM: Shape = { kind: "map", fields: [["v", { kind: "cell" }]] };

export const FIELDED: readonly (readonly [string, Kind, Shape])[] = [
  ["list:fields", "list", { kind: "list", item: ITEM }],
  ["tree:fields", "tree", { kind: "tree", item: ITEM }],
];
