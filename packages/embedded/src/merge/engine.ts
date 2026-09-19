import type { ContainerKind } from "./operation.js";
import { compareBytes } from "./identity.js";

/**
 * The merge engine: authored operations in, materialized container state out.
 *
 * Everything here is a pure function of the delivered groups, so two replicas holding the same set
 * agree whatever order they received it in. That is the property the semantic corpus exists to
 * check, and it is why nothing in this module reads a clock, a delivery index, or an arrival order.
 */

export type MergeScalar =
  | { readonly type: "null" }
  | { readonly type: "boolean"; readonly value: boolean }
  | { readonly type: "string"; readonly value: string }
  | { readonly type: "integer"; readonly value: string }
  /**
   * A float as the raw bits it was carried as, in hex.
   *
   * Equality is over the value currency's own bytes, and `+0` and `-0` are one number but two
   * values; the number itself is derived only when a projection renders it.
   */
  | { readonly type: "float"; readonly bits: string }
  | { readonly type: "bytes"; readonly base64: string }
  | { readonly type: "container"; readonly containerId: string; readonly kind: ContainerKind }
  | { readonly type: "array"; readonly items: readonly MergeScalar[] }
  | {
      readonly type: "object";
      readonly entries: readonly { readonly key: string; readonly value: MergeScalar }[];
    };

export type { ContainerKind } from "./operation.js";

/** Where inside its owner's value a published container sits. */
export type OwnerPath = readonly ({ readonly key: string } | { readonly index: string })[];

export type MarkAffinity = { readonly start: string; readonly end: string };

type Contribution = { readonly containerId: string };

/**
 * One readable operation. `id` is `actor:counter:ordinal`; every field beyond the discriminant is
 * exactly what `frame.ts` reads off the wire, spelled as the scenario corpus spells it.
 */
export type Operation = { readonly id: string } & (
  | {
      readonly type: "containerCreate";
      readonly kind: ContainerKind;
      readonly owner: { readonly operationId: string; readonly path: OwnerPath };
    }
  | { readonly type: "groupVisibilityAssign"; readonly groupId: string; readonly visible: boolean }
  | (Contribution & { readonly type: "registerAssign"; readonly value: MergeScalar })
  | (Contribution & { readonly type: "setAdd"; readonly value: MergeScalar })
  | (Contribution & { readonly type: "setRetract"; readonly value: MergeScalar })
  | (Contribution & { readonly type: "countAdd"; readonly delta: string })
  | (Contribution & {
      readonly type: "mapAssign";
      readonly key: string;
      readonly value: MergeScalar;
    })
  | (Contribution & { readonly type: "mapRetract"; readonly key: string })
  | (Contribution & {
      readonly type: "sequenceInsert";
      readonly elementId: string;
      readonly afterPositionId: string | null;
      readonly value: MergeScalar;
    })
  | (Contribution & {
      readonly type: "sequenceMove";
      readonly elementId: string;
      readonly afterPositionId: string | null;
    })
  | (Contribution & { readonly type: "sequenceRetract"; readonly elementId: string })
  | (Contribution & {
      readonly type: "textInsert";
      readonly afterScalarId: string | null;
      readonly text: string;
    })
  | (Contribution & { readonly type: "textRetract"; readonly scalarIds: readonly string[] })
  | (Contribution & {
      readonly type: "textMarkAssign";
      readonly scalarIds: readonly string[];
      readonly key: string;
      readonly value: MergeScalar;
      readonly affinity: MarkAffinity;
    })
  | (Contribution & {
      readonly type: "textMarkRetract";
      readonly scalarIds: readonly string[];
      readonly key: string;
      readonly affinity: MarkAffinity;
    })
  | (Contribution & {
      readonly type: "treeInsert";
      readonly nodeId: string;
      readonly parentNodeId: string | null;
      readonly afterPositionId: string | null;
      readonly value: MergeScalar;
    })
  | (Contribution & {
      readonly type: "treeMove";
      readonly nodeId: string;
      readonly parentNodeId: string | null;
      readonly afterPositionId: string | null;
    })
  | (Contribution & { readonly type: "treeRetract"; readonly nodeId: string })
);

export type OperationOf<T extends Operation["type"]> = Extract<Operation, { type: T }>;

export type Group = {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
  readonly epoch: string;
  readonly dependencyGroupIds: readonly string[];
  readonly operations: readonly Operation[];
};

export type Container = { readonly id: string; readonly kind: ContainerKind };

/** `[causalHeight, actor, counter, ordinal]`, compared in that order and height-major. */
type Priority = readonly [bigint, string, bigint, bigint];

export type Located<O extends Operation = Operation> = {
  readonly group: Group;
  readonly operation: O;
  readonly priority: Priority;
};

const encoder = new TextEncoder();

const comparePriority = (left: Priority, right: Priority): number => {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  const actor = compareBytes(encoder.encode(left[1]), encoder.encode(right[1]));
  if (actor !== 0) return actor;
  if (left[2] !== right[2]) return left[2] < right[2] ? -1 : 1;
  return left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0;
};

const ordinal = (operation: Operation): bigint =>
  BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1));

/**
 * A group's causal height is one past the greatest height it depends on.
 *
 * Height leads the priority key, so a group that saw more of the history wins against one that saw
 * less regardless of who authored it. Identity only breaks ties between genuinely concurrent work.
 */
const heights = (groups: ReadonlyMap<string, Group>): ReadonlyMap<string, bigint> => {
  const result = new Map<string, bigint>();
  const visiting = new Set<string>();
  const visit = (id: string): bigint => {
    const existing = result.get(id);
    if (existing !== undefined) return existing;
    if (visiting.has(id)) throw new Error(`dependency cycle at ${id}`);
    const group = groups.get(id);
    if (group === undefined) throw new Error(`unknown group ${id}`);
    visiting.add(id);
    let height = 0n;
    for (const dependency of group.dependencyGroupIds) {
      const candidate = visit(dependency) + 1n;
      if (candidate > height) height = candidate;
    }
    visiting.delete(id);
    result.set(id, height);
    return height;
  };
  for (const id of groups.keys()) visit(id);
  return result;
};

/**
 * The groups a delivery actually admits.
 *
 * A group joins only when it belongs to this epoch and every dependency has already joined, so a
 * group whose cause has not arrived contributes nothing until it does — and one belonging to
 * another epoch contributes nothing ever.
 */
const reachableGroups = (
  scenario: { readonly epoch: string; readonly groups: readonly Group[] },
  delivery: readonly string[],
): Map<string, Group> => {
  const delivered = new Set(delivery);
  const reachable = new Map<string, Group>();
  let changed = true;
  while (changed) {
    changed = false;
    for (const group of scenario.groups) {
      if (reachable.has(group.id)) continue;
      if (!delivered.has(group.id) || group.epoch !== scenario.epoch) continue;
      if (!group.dependencyGroupIds.every((id) => reachable.has(id))) continue;
      reachable.set(group.id, group);
      changed = true;
    }
  }
  return reachable;
};

/**
 * Every authored (non-control) operation a set of groups makes visible, in priority order.
 *
 * Heights come from the whole scenario rather than from `reachable`, because a group's causal
 * height is a fact about how much history it saw — not about how much of that history the caller
 * happens to be looking at. Deriving it from a subset would let the same group outrank itself
 * depending on the window.
 *
 * A visibility control is a sole-operation group targeting one of its own actor's groups; the
 * highest-priority control wins, so a hide can be undone by a later reveal and the outcome does not
 * depend on arrival order. A control group is never itself hidden — otherwise a reveal could be
 * silenced by the very hide it was authored to undo.
 */
export const visibleOperationsFromGroups = (
  allGroups: readonly Group[],
  reachable: ReadonlyMap<string, Group>,
): Located[] => {
  const height = heights(new Map(allGroups.map((group) => [group.id, group])));
  const priority = (group: Group, operation: Operation): Priority => [
    height.get(group.id) ?? 0n,
    group.actorId,
    BigInt(group.counter),
    ordinal(operation),
  ];

  const controls = new Map<string, { priority: Priority; visible: boolean }>();
  for (const group of reachable.values()) {
    for (const operation of group.operations) {
      if (operation.type !== "groupVisibilityAssign") continue;
      const candidate = priority(group, operation);
      const target = operation.groupId;
      const previous = controls.get(target);
      if (previous === undefined || comparePriority(previous.priority, candidate) < 0) {
        controls.set(target, { priority: candidate, visible: operation.visible });
      }
    }
  }

  const located: Located[] = [];
  for (const group of reachable.values()) {
    const control = group.operations.every((o) => o.type === "groupVisibilityAssign");
    if (!control && controls.get(group.id)?.visible === false) continue;
    for (const operation of group.operations) {
      if (operation.type === "groupVisibilityAssign") continue;
      located.push({ group, operation, priority: priority(group, operation) });
    }
  }
  located.sort((left, right) => comparePriority(left.priority, right.priority));
  return located;
};

/**
 * Every authored operation a delivery reaches, hidden ones included.
 *
 * Text needs this: a scalar anchors the one inserted after it, so hiding a group must not delete
 * the anchors its scalars provide — otherwise everything a peer wrote after them would be orphaned
 * and vanish too. Visibility decides what is *shown*, not what holds the sequence together.
 */
export const locatedOperations = (
  scenario: { readonly epoch: string; readonly groups: readonly Group[] },
  delivery: readonly string[],
): Located[] => {
  const height = heights(new Map(scenario.groups.map((group) => [group.id, group])));
  const located: Located[] = [];
  for (const group of reachableGroups(scenario, delivery).values()) {
    for (const operation of group.operations) {
      if (operation.type === "groupVisibilityAssign") continue;
      located.push({
        group,
        operation,
        priority: [
          height.get(group.id) ?? 0n,
          group.actorId,
          BigInt(group.counter),
          ordinal(operation),
        ],
      });
    }
  }
  located.sort((left, right) => comparePriority(left.priority, right.priority));
  return located;
};

/** Every authored operation one delivery makes visible. */
export const visibleOperations = (
  scenario: { readonly epoch: string; readonly groups: readonly Group[] },
  delivery: readonly string[],
): { located: Located[]; height: ReadonlyMap<string, bigint> } => {
  const reachable = reachableGroups(scenario, delivery);
  return {
    located: visibleOperationsFromGroups(scenario.groups, reachable),
    height: heights(new Map(scenario.groups.map((group) => [group.id, group]))),
  };
};

export { comparePriority, ordinal, heights, reachableGroups };
export type { Priority };
