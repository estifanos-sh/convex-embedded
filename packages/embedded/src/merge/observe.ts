/**
 * What each container kind makes of the operations scoped to it.
 *
 * Ordered kinds share one rule: a placement's children hang off it by anchor, siblings sort by
 * descending priority, and the walk is depth-first from the absent anchor. That is what makes two
 * replicas agree on order without exchanging indexes.
 */

import { compareBytes } from "./identity.js";
import { comparePriority, type MergeScalar, type Located, type OperationOf } from "./engine.js";
import { mapAssigns, maxByPriority, retractedIds, scalarKey, type Coverage } from "./state.js";
import { buildTree, type TreeNode } from "./tree.js";

const encoder = new TextEncoder();

const byBytes = (left: string, right: string): number =>
  compareBytes(encoder.encode(left), encoder.encode(right));

export type Entry = { readonly key: string; readonly value: MergeScalar };
export type Element = { readonly id: string; readonly value: MergeScalar };
export type Mark = { readonly item: string; readonly key: string; readonly value: MergeScalar };

/** One container's materialized state, in the spelling the corpus and the projection read. */
export type Observation =
  | { readonly kind: "register"; readonly assigned: false }
  | { readonly kind: "register"; readonly assigned: true; readonly value: MergeScalar }
  | { readonly kind: "count"; readonly value: string }
  | { readonly kind: "set"; readonly values: readonly MergeScalar[] }
  | { readonly kind: "map"; readonly entries: readonly Entry[] }
  | { readonly kind: "sequence"; readonly elements: readonly Element[] }
  | {
      readonly kind: "text";
      readonly text: string;
      readonly scalars: readonly string[];
      readonly marks: readonly Mark[];
    }
  | { readonly kind: "tree"; readonly roots: readonly TreeNode<MergeScalar>[] };

export const observeRegister = (operations: readonly Located[]): Observation => {
  const winner = maxByPriority(
    operations.flatMap((item) =>
      item.operation.type === "registerAssign" ? [{ ...item, operation: item.operation }] : [],
    ),
  );
  return winner === undefined
    ? { kind: "register", assigned: false }
    : { kind: "register", assigned: true, value: winner.operation.value };
};

export const observeCount = (operations: readonly Located[]): Observation => {
  let value = 0n;
  for (const { operation } of operations) {
    if (operation.type === "countAdd") value += BigInt(operation.delta);
  }
  // Exact: a count is a sum of signed integers, never a float, so it has no rounding to disagree on.
  return { kind: "count", value: value.toString() };
};

export const observeSet = (operations: readonly Located[], coverage: Coverage): Observation => {
  const retracted = retractedIds(operations, coverage);
  const byValue = new Map<string, MergeScalar>();
  for (const { operation } of operations) {
    if (operation.type !== "setAdd" || retracted.has(operation.id)) continue;
    byValue.set(scalarKey(operation.value), operation.value);
  }
  return {
    kind: "set",
    values: [...byValue.entries()].sort(([l], [r]) => byBytes(l, r)).map(([, value]) => value),
  };
};

export const observeMap = (operations: readonly Located[], coverage: Coverage): Observation => {
  const retracted = retractedIds(operations, coverage);
  const assigns = mapAssigns(operations);
  const keys = [...new Set(assigns.map(({ operation }) => operation.key))].sort(byBytes);
  const entries = keys.flatMap((key): Entry[] => {
    const winner = maxByPriority(
      assigns.filter(({ operation }) => operation.key === key && !retracted.has(operation.id)),
    );
    return winner === undefined ? [] : [{ key, value: winner.operation.value }];
  });
  return { kind: "map", entries };
};

type Placement = Located<OperationOf<"sequenceInsert" | "sequenceMove">> & {
  readonly anchor: string | null;
  readonly item: string;
};

/** A value a placement walk names is one its own insert recorded; anything else is a walk bug. */
const valueOf = (values: ReadonlyMap<string, MergeScalar>, id: string): MergeScalar => {
  const value = values.get(id);
  if (value === undefined) throw new Error(`no value was inserted for ${id}`);
  return value;
};

/**
 * Depth-first from the absent anchor, siblings in descending priority.
 *
 * A losing or retracted placement still anchors the ones that named it, so it is walked through
 * even though it contributes no item — otherwise everything placed after it would vanish with it.
 */
/**
 * The same traversal, keeping the placements that contribute no visible item.
 *
 * A binding needs them: a stable position anchored on a retracted or losing placement still has to
 * resolve, and it resolves to the gap that placement would have occupied. Dropping them here would
 * leave the binding unable to answer where such a token points.
 */
const placementWalk = (
  placements: readonly Placement[],
  winners: ReadonlyMap<string, Placement>,
  retracted: ReadonlySet<string>,
): { readonly item: string; readonly placement: Placement; readonly visible: boolean }[] => {
  const children = new Map<string | null, Placement[]>();
  for (const placement of placements) {
    const bucket = children.get(placement.anchor) ?? [];
    bucket.push(placement);
    children.set(placement.anchor, bucket);
  }
  for (const bucket of children.values()) {
    bucket.sort((left, right) => comparePriority(right.priority, left.priority));
  }
  const result: { item: string; placement: Placement; visible: boolean }[] = [];
  const visiting = new Set<string>();
  const visit = (anchor: string | null): void => {
    for (const placement of children.get(anchor) ?? []) {
      if (visiting.has(placement.operation.id)) continue;
      visiting.add(placement.operation.id);
      const visible =
        winners.get(placement.item)?.operation.id === placement.operation.id &&
        !retracted.has(placement.item);
      result.push({ item: placement.item, placement, visible });
      visit(placement.operation.id);
      visiting.delete(placement.operation.id);
    }
  };
  visit(null);
  return result;
};

const placementOrder = (
  placements: readonly Placement[],
  winners: ReadonlyMap<string, Placement>,
  retracted: ReadonlySet<string>,
): string[] =>
  placementWalk(placements, winners, retracted)
    .filter((step) => step.visible)
    .map((step) => step.item);

/**
 * The placements, values and winners a sequence resolves to.
 *
 * Split out of the observer because a binding needs more of it than a value: the winning placement
 * is an element's stable position, and the losing and retracted ones still have to be locatable.
 */
export const sequenceState = (
  operations: readonly Located[],
): {
  readonly values: ReadonlyMap<string, MergeScalar>;
  readonly placements: readonly Placement[];
  readonly winners: ReadonlyMap<string, Placement>;
  readonly retracted: ReadonlySet<string>;
} => {
  const values = new Map<string, MergeScalar>();
  const placements: Placement[] = [];
  const retracted = new Set<string>();
  for (const item of operations) {
    const { operation } = item;
    if (operation.type === "sequenceInsert") values.set(operation.elementId, operation.value);
    if (operation.type === "sequenceInsert" || operation.type === "sequenceMove") {
      placements.push({
        ...item,
        operation,
        anchor: operation.afterPositionId,
        item: operation.elementId,
      });
    } else if (operation.type === "sequenceRetract") retracted.add(operation.elementId);
  }
  const winners = new Map<string, Placement>();
  for (const placement of placements) {
    if (!values.has(placement.item)) continue;
    const previous = winners.get(placement.item);
    if (previous === undefined || comparePriority(previous.priority, placement.priority) < 0) {
      winners.set(placement.item, placement);
    }
  }
  return { values, placements, winners, retracted };
};

export const observeSequence = (operations: readonly Located[]): Observation => {
  const { values, placements, winners, retracted } = sequenceState(operations);
  return {
    kind: "sequence",
    elements: placementOrder(placements, winners, retracted).map((id) => ({
      id,
      value: valueOf(values, id),
    })),
  };
};

export { placementOrder, placementWalk, byBytes };
export type { Placement };

type TreePlacement = Located<OperationOf<"treeInsert" | "treeMove">> & {
  readonly node: string;
  readonly parent: string | null;
};

/**
 * A tree, with cycles broken by demoting the lowest-priority placement in the cycle.
 *
 * Concurrent moves can each be individually legal and jointly form a cycle, so one has to give way.
 * The one that gives way is the weakest in the cycle, and it falls back to its own next-best
 * placement rather than disappearing — a node never loses its content because two peers disagreed
 * about where it belongs.
 */
/**
 * A tree's resolved shape: where each node ended up, which placement put it there, and whether it
 * is hidden.
 *
 * The binding needs the placement identity and the resolved parent, neither of which is a value, so
 * the derivation is shared rather than duplicated — a second copy of cycle-breaking would be a
 * second answer to which placement lost.
 */
export const treeState = (
  operations: readonly Located[],
): {
  readonly values: ReadonlyMap<string, MergeScalar>;
  readonly parents: ReadonlyMap<string, string | null>;
  readonly placementOf: (node: string) => string | undefined;
  readonly orderChildren: (parent: string | null) => string[];
  readonly hidden: (node: string) => boolean;
} => {
  const values = new Map<string, MergeScalar>();
  const candidates = new Map<string, TreePlacement[]>();
  const retracted = new Set<string>();
  for (const item of operations) {
    const { operation } = item;
    if (operation.type === "treeInsert") values.set(operation.nodeId, operation.value);
    if (operation.type === "treeInsert" || operation.type === "treeMove") {
      const bucket = candidates.get(operation.nodeId) ?? [];
      bucket.push({ ...item, operation, node: operation.nodeId, parent: operation.parentNodeId });
      candidates.set(operation.nodeId, bucket);
    } else if (operation.type === "treeRetract") retracted.add(operation.nodeId);
  }
  for (const bucket of candidates.values()) {
    bucket.sort((left, right) => comparePriority(right.priority, left.priority));
  }

  const selectedIndex = new Map([...candidates.keys()].map((node) => [node, 0]));
  const selected = (node: string): TreePlacement | undefined =>
    candidates.get(node)?.[selectedIndex.get(node) ?? 0];

  for (;;) {
    let cycle: string[] | undefined;
    for (const start of candidates.keys()) {
      const path: string[] = [];
      const positions = new Map<string, number>();
      let cursor: string | null = start;
      while (cursor !== null && values.has(cursor)) {
        const position = positions.get(cursor);
        if (position !== undefined) {
          cycle = path.slice(position);
          break;
        }
        positions.set(cursor, path.length);
        path.push(cursor);
        cursor = selected(cursor)?.parent ?? null;
      }
      if (cycle !== undefined) break;
    }
    if (cycle === undefined) break;
    let loser: { node: string; placement: TreePlacement } | undefined;
    for (const node of cycle) {
      const placement = selected(node);
      if (placement === undefined) continue;
      if (
        loser === undefined ||
        comparePriority(loser.placement.priority, placement.priority) > 0
      ) {
        loser = { node, placement };
      }
    }
    if (loser === undefined) break;
    selectedIndex.set(loser.node, (selectedIndex.get(loser.node) ?? 0) + 1);
  }

  const resolvedParents = new Map<string, string | null>();
  for (const node of values.keys()) resolvedParents.set(node, selected(node)?.parent ?? null);

  const orderChildren = (parent: string | null): string[] => {
    const byAnchor = new Map<string | null, TreePlacement[]>();
    for (const bucket of candidates.values()) {
      for (const placement of bucket) {
        if (placement.parent !== parent) continue;
        const anchor = placement.operation.afterPositionId;
        const list = byAnchor.get(anchor) ?? [];
        list.push(placement);
        byAnchor.set(anchor, list);
      }
    }
    for (const bucket of byAnchor.values()) {
      bucket.sort((left, right) => comparePriority(right.priority, left.priority));
    }
    const ordered: string[] = [];
    const visiting = new Set<string>();
    const visit = (anchor: string | null): void => {
      for (const placement of byAnchor.get(anchor) ?? []) {
        const token = placement.operation.id;
        if (visiting.has(token)) continue;
        visiting.add(token);
        if (
          selected(placement.node)?.operation.id === token &&
          resolvedParents.get(placement.node) === parent
        ) {
          ordered.push(placement.node);
        }
        visit(token);
        visiting.delete(token);
      }
    };
    visit(null);
    if (parent === null) {
      // A node whose every placement lost cycle-breaking has no parent left to hang from, so it
      // stands at the root rather than vanishing with the placement that lost.
      const implicit = [...values.keys()]
        .filter((node) => selected(node) === undefined)
        .sort(byBytes);
      ordered.push(...implicit);
    }
    return ordered;
  };

  /** Retraction is inherited: a retracted node takes its descendants with it. */
  const hidden = (node: string): boolean => {
    const seen = new Set<string>();
    let cursor: string | null = node;
    while (cursor !== null && !seen.has(cursor)) {
      if (retracted.has(cursor)) return true;
      seen.add(cursor);
      cursor = resolvedParents.get(cursor) ?? null;
    }
    return false;
  };

  return {
    values,
    parents: resolvedParents,
    placementOf: (node: string) => selected(node)?.operation.id,
    orderChildren,
    hidden,
  };
};

export const observeTree = (operations: readonly Located[]): Observation => {
  const { values, orderChildren, hidden } = treeState(operations);
  const roots = orderChildren(null).filter((node) => !hidden(node));
  return {
    kind: "tree",
    roots: buildTree(
      roots,
      (node) => node,
      (node) => orderChildren(node).filter((child) => !hidden(child)),
      (node) => valueOf(values, node),
    ),
  };
};
