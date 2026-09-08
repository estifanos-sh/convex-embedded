/**
 * The merge engine: authored operations in, materialized container state out.
 *
 * Everything here is a pure function of the delivered groups, so two replicas holding the same set
 * agree whatever order they received it in. That is the property the semantic corpus exists to
 * check, and it is why nothing in this module reads a clock, a delivery index, or an arrival order.
 */

export type CrdtScalar =
  | { readonly type: "null" }
  | { readonly type: "boolean"; readonly value: boolean }
  | { readonly type: "string"; readonly value: string }
  | { readonly type: "bigint"; readonly value: string }
  /**
   * A float, and — when it was read from the wire — the raw bits it was carried as.
   *
   * Equality is over the value currency's own bytes, and `+0` and `-0` are one number but two
   * values. A scenario written by hand carries no bits and compares by the number alone.
   */
  | { readonly type: "number"; readonly value: number; readonly bits?: string }
  | { readonly type: "bytes"; readonly base64: string }
  | { readonly type: "container"; readonly containerId: string; readonly kind: ContainerKind }
  | { readonly type: "array"; readonly items: readonly CrdtScalar[] }
  | {
      readonly type: "object";
      readonly entries: readonly { readonly key: string; readonly value: CrdtScalar }[];
    };

export type ContainerKind = "register" | "count" | "set" | "map" | "sequence" | "text" | "tree";

export type Operation = Readonly<Record<string, unknown>> & {
  readonly type: string;
  readonly id: string;
};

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

export type Located = {
  readonly group: Group;
  readonly operation: Operation;
  readonly priority: Priority;
};

const encoder = new TextEncoder();

const compareBytes = (left: Uint8Array, right: Uint8Array): number => {
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    if (left[index] !== right[index]) return left[index]! - right[index]!;
  }
  return left.length - right.length;
};

const comparePriority = (left: Priority, right: Priority): number => {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  const actor = compareBytes(encoder.encode(left[1]), encoder.encode(right[1]));
  if (actor !== 0) return actor;
  if (left[2] !== right[2]) return left[2] < right[2] ? -1 : 1;
  return left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0;
};

const ordinalOf = (operation: Operation): bigint =>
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
  const heightOf = heights(new Map(allGroups.map((group) => [group.id, group])));
  const priorityOf = (group: Group, operation: Operation): Priority => [
    heightOf.get(group.id) ?? 0n,
    group.actorId,
    BigInt(group.counter),
    ordinalOf(operation),
  ];

  const controls = new Map<string, { priority: Priority; visible: boolean }>();
  for (const group of reachable.values()) {
    for (const operation of group.operations) {
      if (operation.type !== "groupVisibilityAssign") continue;
      const candidate = priorityOf(group, operation);
      const target = operation.groupId as string;
      const previous = controls.get(target);
      if (previous === undefined || comparePriority(previous.priority, candidate) < 0) {
        controls.set(target, { priority: candidate, visible: operation.visible as boolean });
      }
    }
  }

  const located: Located[] = [];
  for (const group of reachable.values()) {
    const isControl = group.operations.every((o) => o.type === "groupVisibilityAssign");
    if (!isControl && controls.get(group.id)?.visible === false) continue;
    for (const operation of group.operations) {
      if (operation.type === "groupVisibilityAssign") continue;
      located.push({ group, operation, priority: priorityOf(group, operation) });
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
  const heightOf = heights(new Map(scenario.groups.map((group) => [group.id, group])));
  const located: Located[] = [];
  for (const group of reachableGroups(scenario, delivery).values()) {
    for (const operation of group.operations) {
      if (operation.type === "groupVisibilityAssign") continue;
      located.push({
        group,
        operation,
        priority: [
          heightOf.get(group.id) ?? 0n,
          group.actorId,
          BigInt(group.counter),
          ordinalOf(operation),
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
): { located: Located[]; heightOf: ReadonlyMap<string, bigint> } => {
  const reachable = reachableGroups(scenario, delivery);
  return {
    located: visibleOperationsFromGroups(scenario.groups, reachable),
    heightOf: heights(new Map(scenario.groups.map((group) => [group.id, group]))),
  };
};

export { comparePriority, compareBytes, ordinalOf, heights, reachableGroups };
export type { Priority };
