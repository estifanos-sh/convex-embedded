/**
 * What each container kind makes of the operations scoped to it.
 *
 * Ordered kinds share one rule: a placement's children hang off it by anchor, siblings sort by
 * descending priority, and the walk is depth-first from the absent anchor. That is what makes two
 * replicas agree on order without exchanging indexes.
 */

import {
  byBytes,
  comparePriority,
  mapAssigns,
  maxByPriority,
  retractedIds,
  scalarKey,
} from "./located.js";
import type { Located, MergeScalar, OperationOf } from "./model.js";
import type { State } from "./state.js";
import { Text } from "./text.js";
import { forest, type TreeNode } from "./tree.js";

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

type Placement = Located<OperationOf<"sequenceInsert" | "sequenceMove">> & {
  readonly anchor: string | null;
  readonly item: string;
};

type TreePlacement = Located<OperationOf<"treeInsert" | "treeMove">> & {
  readonly node: string;
  readonly parent: string | null;
};

/** A value a placement walk names is one its own insert recorded; anything else is a walk bug. */
const inserted = (values: ReadonlyMap<string, MergeScalar>, id: string): MergeScalar => {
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
const placementOrder = (
  placements: readonly Placement[],
  winners: ReadonlyMap<string, Placement>,
  retracted: ReadonlySet<string>,
): string[] => {
  const children = new Map<string | null, Placement[]>();
  for (const placement of placements) {
    const bucket = children.get(placement.anchor) ?? [];
    bucket.push(placement);
    children.set(placement.anchor, bucket);
  }
  for (const bucket of children.values()) {
    bucket.sort((left, right) => comparePriority(right.priority, left.priority));
  }
  const result: string[] = [];
  const visiting = new Set<string>();
  const visit = (anchor: string | null): void => {
    for (const placement of children.get(anchor) ?? []) {
      if (visiting.has(placement.operation.id)) continue;
      visiting.add(placement.operation.id);
      if (
        winners.get(placement.item)?.operation.id === placement.operation.id &&
        !retracted.has(placement.item)
      ) {
        result.push(placement.item);
      }
      visit(placement.operation.id);
      visiting.delete(placement.operation.id);
    }
  };
  visit(null);
  return result;
};

/** The observation of each kind over the operations scoped to one container. */
export class Observe {
  readonly #state: State;

  constructor(state: State) {
    this.#state = state;
  }

  register(operations: readonly Located[]): Observation {
    const winner = maxByPriority(
      operations.flatMap((item) =>
        item.operation.type === "registerAssign" ? [{ ...item, operation: item.operation }] : [],
      ),
    );
    return winner === undefined
      ? { kind: "register", assigned: false }
      : { kind: "register", assigned: true, value: winner.operation.value };
  }

  count(operations: readonly Located[]): Observation {
    let value = 0n;
    for (const { operation } of operations) {
      if (operation.type === "countAdd") value += BigInt(operation.delta);
    }
    // Exact: a count is a sum of signed integers, never a float, so it has no rounding to disagree
    // on.
    return { kind: "count", value: value.toString() };
  }

  set(operations: readonly Located[]): Observation {
    const retracted = retractedIds(operations, this.#state.coverage);
    const byValue = new Map<string, MergeScalar>();
    for (const { operation } of operations) {
      if (operation.type !== "setAdd" || retracted.has(operation.id)) continue;
      byValue.set(scalarKey(operation.value), operation.value);
    }
    return {
      kind: "set",
      values: [...byValue.entries()].sort(([l], [r]) => byBytes(l, r)).map(([, value]) => value),
    };
  }

  map(operations: readonly Located[]): Observation {
    const retracted = retractedIds(operations, this.#state.coverage);
    const assigns = mapAssigns(operations);
    const keys = [...new Set(assigns.map(({ operation }) => operation.key))].sort(byBytes);
    const entries = keys.flatMap((key): Entry[] => {
      const winner = maxByPriority(
        assigns.filter(({ operation }) => operation.key === key && !retracted.has(operation.id)),
      );
      return winner === undefined ? [] : [{ key, value: winner.operation.value }];
    });
    return { kind: "map", entries };
  }

  sequence(operations: readonly Located[]): Observation {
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
    return {
      kind: "sequence",
      elements: placementOrder(placements, winners, retracted).map((id) => ({
        id,
        value: inserted(values, id),
      })),
    };
  }

  /**
   * A tree, with cycles broken by demoting the lowest-priority placement in the cycle.
   *
   * Concurrent moves can each be individually legal and jointly form a cycle, so one has to give
   * way. The one that gives way is the weakest in the cycle, and it falls back to its own next-best
   * placement rather than disappearing — a node never loses its content because two peers
   * disagreed about where it belongs.
   */
  tree(operations: readonly Located[]): Observation {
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

    const parents = new Map<string, string | null>();
    for (const node of values.keys()) parents.set(node, selected(node)?.parent ?? null);

    const children = (parent: string | null): string[] => {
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
            parents.get(placement.node) === parent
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
        cursor = parents.get(cursor) ?? null;
      }
      return false;
    };

    return {
      kind: "tree",
      roots: forest(
        children(null).filter((node) => !hidden(node)),
        (node) => node,
        (node) => children(node).filter((child) => !hidden(child)),
        (node) => inserted(values, node),
      ),
    };
  }

  /** `all` holds the hidden operations too: a hidden scalar still anchors the ones after it. */
  text(all: readonly Located[], visible: readonly Located[]): Observation {
    return new Text(this.#state).observe(all, visible);
  }
}
