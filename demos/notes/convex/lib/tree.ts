import { ConvexError, type GenericId } from "convex/values";

type PageId = GenericId<"pages">;

/** A node of a space's page tree, as `e.tree` reads it: pre-order, each naming its parent's `_id`. */
export type Node = { _id?: string; parent?: string | number; page: PageId };

// A tree is written in any order, siblings in the write's order (docs/spec/fields/kinds.yaml,
// Diff): a node placed right after its predecessor sibling, or right after its parent when first,
// lands there whatever stands between, so each write below is one pass over the nodes.

function at(nodes: readonly Node[], page: PageId): number {
  const index = nodes.findIndex((node) => node.page === page);
  if (index < 0) throw new ConvexError({ code: "NOT_FOUND", id: page });
  return index;
}

/** The `_id` of `page`'s node. */
function key(nodes: readonly Node[], page: PageId): string {
  const id = nodes[at(nodes, page)]?._id;
  if (id === undefined) throw new ConvexError({ code: "NOT_FOUND", id: page });
  return id;
}

/** `page` and the pages beneath it: a parent comes before its children in pre-order. */
export function beneath(nodes: readonly Node[], page: PageId): Set<PageId> {
  const ids = new Set([key(nodes, page)]);
  const pages = new Set<PageId>([page]);
  for (const node of nodes) {
    if (node._id === undefined || typeof node.parent !== "string" || !ids.has(node.parent))
      continue;
    ids.add(node._id);
    pages.add(node.page);
  }
  return pages;
}

/** `nodes` with `node` under `parent` (a root when null) after its sibling `after` (first when null). */
function placed(
  nodes: readonly Node[],
  node: Node,
  parent: PageId | null,
  after: PageId | null,
): Node[] {
  const under = parent === null ? undefined : key(nodes, parent);
  const index =
    after === null ? (parent === null ? 0 : at(nodes, parent) + 1) : at(nodes, after) + 1;
  if (after !== null && nodes[index - 1]?.parent !== under)
    throw new ConvexError({ code: "MOVED", id: after });
  const { parent: _, ...rest } = node;
  const next: Node = under === undefined ? rest : { ...rest, parent: under };
  return [...nodes.slice(0, index), next, ...nodes.slice(index)];
}

/** `nodes` with a new node for `page`. */
export function added(
  nodes: readonly Node[],
  page: PageId,
  parent: PageId | null,
  after: PageId | null,
): Node[] {
  return placed(nodes, { page }, parent, after);
}

/** `nodes` with `page`'s node, its subtree following it, under `parent` after `after`. */
export function moved(
  nodes: readonly Node[],
  page: PageId,
  parent: PageId | null,
  after: PageId | null,
): Node[] {
  if (parent !== null && beneath(nodes, page).has(parent))
    throw new ConvexError({ code: "CYCLE", id: page });
  const index = at(nodes, page);
  const node = nodes[index];
  if (node === undefined) throw new ConvexError({ code: "NOT_FOUND", id: page });
  return placed([...nodes.slice(0, index), ...nodes.slice(index + 1)], node, parent, after);
}

/** `nodes` without the nodes of `pages`. */
export function dropped(nodes: readonly Node[], pages: ReadonlySet<PageId>): Node[] {
  return nodes.filter((node) => !pages.has(node.page));
}
