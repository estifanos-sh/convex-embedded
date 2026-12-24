/** {@link Diff} */

import { EmbeddedInvariantError } from "../../lib/error";
import type { Chunk } from "./codec";
import { type Item, ItemId } from "./items";
import { type Ids } from "./ids";
import { keyedSpans } from "./list";
import type { Span } from "./text";
import type { Diff } from "../../../../../docs/spec/fields/kinds.yaml";

export interface Vertex {
  readonly key: Span;
  readonly item: Item;
  readonly parent: ItemId | undefined;
}

const unentered = (): never => {
  throw new EmbeddedInvariantError("sequence: a tree's node with no index entry");
};

const ROOT = "";

export function renderTree(chunks: readonly Chunk[], ids: readonly Ids[]): Vertex[] {
  const parents = new Map<string, ItemId | undefined>();
  for (const each of ids)
    for (const entry of each.entries)
      parents.set(entry.id.name, (entry.node ?? unentered()).parent);
  const keyed = keyedSpans(chunks);
  const children = new Map<string, number[]>();
  keyed.forEach(([, item], at) => {
    if (!parents.has(item.id.name)) unentered();
    const name = parents.get(item.id.name)?.name ?? ROOT;
    const kids = children.get(name);
    if (kids === undefined) children.set(name, [at]);
    else kids.push(at);
  });
  const out: Vertex[] = [];
  const stack: number[] = [];
  const push = (parent: string): void => {
    const kids = children.get(parent) ?? [];
    for (let at = kids.length - 1; at >= 0; at--) stack.push(kids[at] ?? 0);
  };
  push(ROOT);
  for (let at = stack.pop(); at !== undefined; at = stack.pop()) {
    const entry = keyed[at];
    if (entry === undefined) continue;
    const [key, item] = entry;
    out.push({ key, item, parent: parents.get(item.id.name) });
    push(item.id.name);
  }
  return out;
}
