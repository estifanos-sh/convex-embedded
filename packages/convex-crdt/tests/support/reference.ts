import type { CanonicalValue, Group, Operation, Scenario } from "../../src/conformance.js";

type Priority = readonly [height: bigint, actorId: string, counter: bigint, ordinal: bigint];
type LocatedOperation = { group: Group; operation: Operation; priority: Priority };
type RetractionCoverage = ReadonlyMap<string, ReadonlySet<string>>;

function compareBytes(left: string, right: string): number {
  const encoder = new TextEncoder();
  const leftBytes = encoder.encode(left);
  const rightBytes = encoder.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

function comparePriority(left: Priority, right: Priority): number {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  return (
    compareBytes(left[1], right[1]) ||
    (left[2] < right[2] ? -1 : left[2] > right[2] ? 1 : 0) ||
    (left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0)
  );
}

function operationOrdinal(operation: Operation): bigint {
  return BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1));
}

function heights(groups: ReadonlyMap<string, Group>): ReadonlyMap<string, bigint> {
  const result = new Map<string, bigint>();
  const visiting = new Set<string>();
  const visit = (id: string): bigint => {
    const existing = result.get(id);
    if (existing !== undefined) return existing;
    if (visiting.has(id)) throw new Error(`dependency cycle at ${id}`);
    const group = groups.get(id);
    if (group === undefined) throw new Error(`unknown group ${id}`);
    visiting.add(id);
    const height = group.dependencyGroupIds.reduce((maximum, dependency) => {
      const candidate = visit(dependency) + 1n;
      return candidate > maximum ? candidate : maximum;
    }, 0n);
    visiting.delete(id);
    result.set(id, height);
    return height;
  };
  for (const id of groups.keys()) visit(id);
  return result;
}

function priority(group: Group, operation: Operation, height: bigint): Priority {
  return [height, group.actorId, BigInt(group.counter), operationOrdinal(operation)];
}

function reachableGroups(scenario: Scenario, delivery: readonly string[]): Map<string, Group> {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const delivered = new Set(delivery);
  const reachable = new Map<string, Group>();
  let changed = true;
  while (changed) {
    changed = false;
    for (const id of delivered) {
      const group = definitions.get(id);
      if (
        group !== undefined &&
        group.epoch === scenario.epoch &&
        group.dependencyGroupIds.every((dependency) => reachable.has(dependency)) &&
        !reachable.has(id)
      ) {
        reachable.set(id, group);
        changed = true;
      }
    }
  }
  return reachable;
}

function visibleOperationsFromGroups(
  scenario: Scenario,
  reachable: ReadonlyMap<string, Group>,
): LocatedOperation[] {
  const allHeights = heights(new Map(scenario.groups.map((group) => [group.id, group])));
  const controls = new Map<string, LocatedOperation>();
  for (const group of reachable.values()) {
    for (const operation of group.operations) {
      if (operation.type !== "groupVisibilityAssign") continue;
      const candidate = {
        group,
        operation,
        priority: priority(group, operation, allHeights.get(group.id) ?? 0n),
      };
      const previous = controls.get(operation.groupId);
      if (previous === undefined || comparePriority(previous.priority, candidate.priority) < 0) {
        controls.set(operation.groupId, candidate);
      }
    }
  }
  const result: LocatedOperation[] = [];
  for (const group of reachable.values()) {
    const isControl = group.operations.every(
      (operation) => operation.type === "groupVisibilityAssign",
    );
    const control = controls.get(group.id);
    if (
      !isControl &&
      control?.operation.type === "groupVisibilityAssign" &&
      !control.operation.visible
    ) {
      continue;
    }
    for (const operation of group.operations) {
      if (operation.type === "groupVisibilityAssign") continue;
      result.push({
        group,
        operation,
        priority: priority(group, operation, allHeights.get(group.id) ?? 0n),
      });
    }
  }
  return result;
}

function locatedOperationsFromGroups(
  scenario: Scenario,
  reachable: ReadonlyMap<string, Group>,
): LocatedOperation[] {
  const allHeights = heights(new Map(scenario.groups.map((group) => [group.id, group])));
  return [...reachable.values()].flatMap((group) =>
    group.operations.flatMap((operation) =>
      operation.type === "groupVisibilityAssign"
        ? []
        : [
            {
              group,
              operation,
              priority: priority(group, operation, allHeights.get(group.id) ?? 0n),
            },
          ],
    ),
  );
}

function canonicalKey(value: CanonicalValue): string {
  return JSON.stringify(value);
}

function valueReferencesAreActive(
  value: CanonicalValue,
  activeContainers: ReadonlySet<string>,
): boolean {
  if (value.type === "container") return activeContainers.has(value.containerId);
  if (value.type === "array") {
    return value.items.every((item) => valueReferencesAreActive(item, activeContainers));
  }
  if (value.type === "object") {
    return value.entries.every(({ value: item }) =>
      valueReferencesAreActive(item, activeContainers),
    );
  }
  return true;
}

// Both clauses below run and refuse operations during ordinary evaluation — instrumented, they
// fire eight times across the case corpus and hundreds of times under schedule exhaustion — but
// neither changes an observable result, so deleting either leaves the corpus green. The reason is
// output neutrality rather than unreachability: an operation this filter drops belongs to a
// container that is never emitted anyway, because a container is published exactly once in its
// creating group (law:crdt-field-scope) and one that lost its publication is not reachable from a
// root. So the filter decides nothing a reader can observe, and the parser rules that carry the
// real guarantee — "exactly one matching owner reference" and "not live in its author view" — are
// pinned in TypeScript and Rust.
function operationReferencesAreActive(
  operation: Operation,
  activeContainers: ReadonlySet<string>,
): boolean {
  if ("containerId" in operation && !activeContainers.has(operation.containerId)) return false;
  switch (operation.type) {
    case "registerAssign":
    case "setAdd":
    case "mapAssign":
    case "sequenceInsert":
    case "treeInsert":
    case "textMarkAssign":
      return valueReferencesAreActive(operation.value, activeContainers);
    default:
      return true;
  }
}

function maxByPriority<T extends { priority: Priority }>(items: readonly T[]): T | undefined {
  return items.reduce<T | undefined>(
    (winner, item) =>
      winner === undefined || comparePriority(winner.priority, item.priority) < 0 ? item : winner,
    undefined,
  );
}

function materializedOwnerOperationIds(
  kind: Scenario["containers"][number]["kind"],
  operations: readonly LocatedOperation[],
  coverage: RetractionCoverage,
): ReadonlySet<string> {
  switch (kind) {
    case "register": {
      const winner = maxByPriority(
        operations.filter(
          (
            item,
          ): item is LocatedOperation & {
            operation: Extract<Operation, { type: "registerAssign" }>;
          } => item.operation.type === "registerAssign",
        ),
      );
      return new Set(winner === undefined ? [] : [winner.operation.id]);
    }
    case "set": {
      const retracted = new Set<string>();
      for (const { operation } of operations) {
        if (operation.type === "setRetract") {
          for (const id of coverage.get(operation.id) ?? []) retracted.add(id);
        }
      }
      return new Set(
        operations.flatMap(({ operation }) =>
          operation.type === "setAdd" && !retracted.has(operation.id) ? [operation.id] : [],
        ),
      );
    }
    case "map": {
      const retracted = new Set<string>();
      const assignments = operations.filter(
        (
          item,
        ): item is LocatedOperation & { operation: Extract<Operation, { type: "mapAssign" }> } => {
          if (item.operation.type === "mapRetract") {
            for (const id of coverage.get(item.operation.id) ?? []) retracted.add(id);
          }
          return item.operation.type === "mapAssign";
        },
      );
      const materialized = new Set<string>();
      for (const key of new Set(assignments.map(({ operation }) => operation.key))) {
        const winner = maxByPriority(
          assignments.filter(
            ({ operation }) => operation.key === key && !retracted.has(operation.id),
          ),
        );
        if (winner !== undefined) materialized.add(winner.operation.id);
      }
      return materialized;
    }
    case "sequence": {
      const observation = observeSequence(operations) as {
        elements: { id: string }[];
      };
      return new Set(observation.elements.map(({ id }) => id));
    }
    case "tree": {
      const observation = observeTree(operations) as {
        roots: { id: string; children: unknown[] }[];
      };
      const ids = new Set<string>();
      const visit = (nodes: readonly { id: string; children: unknown[] }[]): void => {
        for (const nodeId of nodes) {
          ids.add(nodeId.id);
          visit(nodeId.children as { id: string; children: unknown[] }[]);
        }
      };
      visit(observation.roots);
      return ids;
    }
    case "count":
    case "text":
      return new Set();
  }
}

function observeValue(operations: readonly LocatedOperation[]): unknown {
  const winner = maxByPriority(
    operations.filter(
      (
        item,
      ): item is LocatedOperation & { operation: Extract<Operation, { type: "registerAssign" }> } =>
        item.operation.type === "registerAssign",
    ),
  );
  return winner === undefined
    ? { kind: "register", assigned: false }
    : { kind: "register", assigned: true, value: winner.operation.value };
}

function observeCount(operations: readonly LocatedOperation[]): unknown {
  let value = 0n;
  for (const { operation } of operations) {
    if (operation.type === "countAdd") value += BigInt(operation.delta);
  }
  return { kind: "count", value: value.toString() };
}

function observeSet(
  operations: readonly LocatedOperation[],
  coverage: RetractionCoverage,
): unknown {
  const adds = new Map<string, { id: string; value: CanonicalValue }>();
  const retracted = new Set<string>();
  for (const { operation } of operations) {
    if (operation.type === "setAdd") adds.set(operation.id, operation);
    if (operation.type === "setRetract") {
      for (const id of coverage.get(operation.id) ?? []) retracted.add(id);
    }
  }
  const byValue = new Map<string, CanonicalValue>();
  for (const [id, add] of adds)
    if (!retracted.has(id)) byValue.set(canonicalKey(add.value), add.value);
  const values = [...byValue.entries()]
    .sort(([left], [right]) => compareBytes(left, right))
    .map(([, value]) => value);
  return { kind: "set", values };
}

function observeMap(
  operations: readonly LocatedOperation[],
  coverage: RetractionCoverage,
): unknown {
  const retracted = new Set<string>();
  const assignments = operations.filter(
    (item): item is LocatedOperation & { operation: Extract<Operation, { type: "mapAssign" }> } => {
      if (item.operation.type === "mapRetract") {
        for (const id of coverage.get(item.operation.id) ?? []) retracted.add(id);
      }
      return item.operation.type === "mapAssign";
    },
  );
  const keys = new Set(assignments.map(({ operation }) => operation.key));
  const entries = [...keys].sort(compareBytes).flatMap((key) => {
    const winner = maxByPriority(
      assignments.filter(({ operation }) => operation.key === key && !retracted.has(operation.id)),
    );
    return winner === undefined ? [] : [{ key, value: winner.operation.value }];
  });
  return { kind: "map", entries };
}

type Placement = LocatedOperation & {
  operation: Extract<Operation, { type: "sequenceInsert" | "sequenceMove" }>;
};

function placementOrder(
  placements: readonly Placement[],
  winners: ReadonlyMap<string, Placement>,
  retracted: ReadonlySet<string>,
): string[] {
  const children = new Map<string | null, Placement[]>();
  for (const placement of placements) {
    const bucket = children.get(placement.operation.afterPositionId) ?? [];
    bucket.push(placement);
    children.set(placement.operation.afterPositionId, bucket);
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
        winners.get(placement.operation.elementId)?.operation.id === placement.operation.id &&
        !retracted.has(placement.operation.elementId)
      ) {
        result.push(placement.operation.elementId);
      }
      visit(placement.operation.id);
      visiting.delete(placement.operation.id);
    }
  };
  visit(null);
  return result;
}

function observeSequence(operations: readonly LocatedOperation[]): unknown {
  const values = new Map<string, CanonicalValue>();
  const placements: Placement[] = [];
  const retracted = new Set<string>();
  for (const item of operations) {
    const { operation } = item;
    if (operation.type === "sequenceInsert") {
      values.set(operation.elementId, operation.value);
      placements.push(item as Placement);
    } else if (operation.type === "sequenceMove") placements.push(item as Placement);
    else if (operation.type === "sequenceRetract") retracted.add(operation.elementId);
  }
  const winners = new Map<string, Placement>();
  for (const placement of placements) {
    if (!values.has(placement.operation.elementId)) continue;
    const previous = winners.get(placement.operation.elementId);
    if (previous === undefined || comparePriority(previous.priority, placement.priority) < 0) {
      winners.set(placement.operation.elementId, placement);
    }
  }
  return {
    kind: "sequence",
    elements: placementOrder(placements, winners, retracted).map((id) => ({
      id,
      value: values.get(id),
    })),
  };
}

type Scalar = {
  id: string;
  value: string;
  after: string | null;
  priority: Priority;
  contributor: string;
  operation: string;
};

type TextMarkOperation = LocatedOperation & {
  operation: Extract<Operation, { type: "textMarkAssign" | "textMarkRetract" }>;
};

export type TextMarkCoverageMutant = "collapseFixedToExpand" | "coverKnownEnclosed";

function textTopology(operations: readonly LocatedOperation[]): Scalar[] {
  const scalars: Scalar[] = [];
  for (const item of operations) {
    const { operation } = item;
    if (operation.type === "textInsert") {
      let after = operation.afterScalarId;
      let offset = 0;
      for (const value of operation.text) {
        const id = `${operation.id}/${offset}`;
        scalars.push({
          id,
          value,
          after,
          priority: item.priority,
          contributor: item.group.id,
          operation: item.operation.id,
        });
        after = id;
        offset += 1;
      }
    }
  }
  const children = new Map<string | null, Scalar[]>();
  for (const scalar of scalars) {
    const bucket = children.get(scalar.after) ?? [];
    bucket.push(scalar);
    children.set(scalar.after, bucket);
  }
  for (const bucket of children.values()) {
    bucket.sort((left, right) => comparePriority(right.priority, left.priority));
  }
  const ordered: Scalar[] = [];
  const visit = (anchor: string | null): void => {
    for (const scalar of children.get(anchor) ?? []) {
      ordered.push(scalar);
      visit(scalar.id);
    }
  };
  visit(null);
  return ordered;
}

function authorView(scenario: Scenario, source: LocatedOperation): LocatedOperation[] {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const dependencyIds = new Set<string>();
  const pending = [...source.group.dependencyGroupIds];
  while (pending.length > 0) {
    const id = pending.pop()!;
    if (dependencyIds.has(id)) continue;
    dependencyIds.add(id);
    pending.push(...(definitions.get(id)?.dependencyGroupIds ?? []));
  }
  const reachable = new Map(
    scenario.groups.filter(({ id }) => dependencyIds.has(id)).map((group) => [group.id, group]),
  );
  const result = visibleOperationsFromGroups(scenario, reachable);
  const allHeights = heights(definitions);
  for (const operation of source.group.operations.slice(
    0,
    Number(operationOrdinal(source.operation)),
  )) {
    if (operation.type !== "groupVisibilityAssign") {
      result.push({
        group: source.group,
        operation,
        priority: priority(source.group, operation, allHeights.get(source.group.id) ?? 0n),
      });
    }
  }
  return result;
}

function authorDependencies(scenario: Scenario, source: LocatedOperation): ReadonlySet<string> {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const result = new Set<string>();
  const pending = [...source.group.dependencyGroupIds];
  while (pending.length > 0) {
    const id = pending.pop()!;
    if (result.has(id)) continue;
    result.add(id);
    pending.push(...(definitions.get(id)?.dependencyGroupIds ?? []));
  }
  return result;
}

function markCoversScalar(
  scenario: Scenario,
  mark: TextMarkOperation,
  scalar: Scalar,
  topology: readonly Scalar[],
  mutant?: TextMarkCoverageMutant,
): boolean {
  const selected = new Set(mark.operation.scalarIds);
  if (selected.has(scalar.id)) return true;
  const authorOperations = authorView(scenario, mark);
  const authorTopology = textTopology(
    locatedOperationsFromGroups(
      scenario,
      new Map(authorOperations.map((item) => [item.group.id, item.group])),
    ).filter((item) =>
      authorOperations.some(({ operation }) => operation.id === item.operation.id),
    ),
  );
  // The first half is load-bearing and the second is a floor. A dependency's scalar can leave the
  // author's view through the retraction filter, so geometry stops excluding it while it is still
  // known; marks-concurrent-visibility.json pins that. The author's own earlier scalar cannot get
  // into the expansion region at all: it is in the author's view, so it sits at or before the
  // anchor that view selects, and coverage starts after that anchor. Reaching it would need a
  // scalar the author both retracted and still sees, which means hiding the retracting group —
  // the mark's own group, which hides the mark with it. Deleting the clause changes no output.
  const known =
    authorDependencies(scenario, mark).has(scalar.contributor) ||
    (scalar.contributor === mark.group.id &&
      BigInt(scalar.operation.slice(scalar.operation.lastIndexOf(":") + 1)) <
        operationOrdinal(mark.operation));
  if (known && mutant !== "coverKnownEnclosed") return false;
  const visibleRetracted = new Set(
    authorOperations.flatMap(({ operation }) =>
      operation.type === "textRetract" ? operation.scalarIds : [],
    ),
  );
  const authorVisible = authorTopology.filter(({ id }) => !visibleRetracted.has(id));
  const first = authorVisible.findIndex(({ id }) => id === mark.operation.scalarIds[0]);
  const last = authorVisible.findIndex(
    ({ id }) => id === mark.operation.scalarIds[mark.operation.scalarIds.length - 1],
  );
  if (first < 0 || last < first) throw new Error(`invalid text mark range ${mark.operation.id}`);
  const affinity =
    mutant === "collapseFixedToExpand"
      ? { start: "expand" as const, end: "expand" as const }
      : mark.operation.affinity;
  if (affinity === undefined)
    throw new Error(`text mark affinity is required at ${mark.operation.id}`);
  const before = affinity.start === "expand" ? authorVisible[first - 1]?.id : undefined;
  const after = affinity.end === "expand" ? authorVisible[last + 1]?.id : undefined;
  const startAnchor = affinity.start === "fixed" ? authorVisible[first]!.id : before;
  const endAnchor = affinity.end === "fixed" ? authorVisible[last]!.id : after;
  const scalarIndex = topology.findIndex(({ id }) => id === scalar.id);
  const startIndex =
    affinity.start === "fixed"
      ? topology.findIndex(({ id }) => id === startAnchor)
      : startAnchor === undefined
        ? 0
        : topology.findIndex(({ id }) => id === startAnchor) + 1;
  const endIndex =
    affinity.end === "fixed"
      ? topology.findIndex(({ id }) => id === endAnchor) + 1
      : endAnchor === undefined
        ? topology.length
        : topology.findIndex(({ id }) => id === endAnchor);
  return scalarIndex >= startIndex && scalarIndex < endIndex;
}

function observeText(
  scenario: Scenario,
  allOperations: readonly LocatedOperation[],
  visibleOperations: readonly LocatedOperation[],
  mutant?: TextMarkCoverageMutant,
): unknown {
  const topology = textTopology(allOperations);
  const retracted = new Set(
    visibleOperations.flatMap(({ operation }) =>
      operation.type === "textRetract" ? operation.scalarIds : [],
    ),
  );
  const visibleContributors = new Set(visibleOperations.map(({ group }) => group.id));
  const visible = topology.filter(
    ({ id, contributor }) => visibleContributors.has(contributor) && !retracted.has(id),
  );
  const markWinners = new Map<string, Map<string, TextMarkOperation>>();
  for (const item of visibleOperations) {
    if (item.operation.type !== "textMarkAssign" && item.operation.type !== "textMarkRetract") {
      continue;
    }
    for (const scalar of topology) {
      if (!markCoversScalar(scenario, item as TextMarkOperation, scalar, topology, mutant))
        continue;
      const keys = markWinners.get(scalar.id) ?? new Map<string, TextMarkOperation>();
      const previous = keys.get(item.operation.key);
      if (previous === undefined || comparePriority(previous.priority, item.priority) < 0) {
        keys.set(item.operation.key, item as TextMarkOperation);
      }
      markWinners.set(scalar.id, keys);
    }
  }
  const visibleIds = new Set(visible.map(({ id }) => id));
  const marks = [...markWinners.entries()]
    .flatMap(([scalar, keys]) =>
      [...keys.entries()].flatMap(([key, item]) =>
        item.operation.type === "textMarkAssign"
          ? [{ item: scalar, key, value: item.operation.value }]
          : [],
      ),
    )
    .filter(({ item }) => visibleIds.has(item))
    .sort((left, right) => {
      const leftIndex = visible.findIndex(({ id }) => id === left.item);
      const rightIndex = visible.findIndex(({ id }) => id === right.item);
      return leftIndex - rightIndex || compareBytes(left.key, right.key);
    });
  return {
    kind: "text",
    text: visible.map(({ value }) => value).join(""),
    scalars: visible.map(({ id }) => id),
    marks,
  };
}

type TreePlacement = LocatedOperation & {
  operation: Extract<Operation, { type: "treeInsert" | "treeMove" }>;
};
export type ReferenceWorkMeter = {
  treeCycleStep(): void;
  treeContainers?: ReadonlySet<string>;
};

function observeTree(operations: readonly LocatedOperation[], meter?: ReferenceWorkMeter): unknown {
  const values = new Map<string, CanonicalValue>();
  const candidates = new Map<string, TreePlacement[]>();
  const retracted = new Set<string>();
  for (const item of operations) {
    const { operation } = item;
    if (operation.type === "treeInsert") values.set(operation.nodeId, operation.value);
    if (operation.type === "treeInsert" || operation.type === "treeMove") {
      const bucket = candidates.get(operation.nodeId) ?? [];
      bucket.push(item as TreePlacement);
      candidates.set(operation.nodeId, bucket);
    } else if (operation.type === "treeRetract") retracted.add(operation.nodeId);
  }
  for (const bucket of candidates.values()) {
    bucket.sort((left, right) => comparePriority(right.priority, left.priority));
  }
  const selectedIndex = new Map([...candidates.keys()].map((nodeId) => [nodeId, 0]));
  const selected = (nodeId: string): TreePlacement | undefined =>
    candidates.get(nodeId)?.[selectedIndex.get(nodeId) ?? 0];
  while (true) {
    let cycle: string[] | undefined;
    for (const start of candidates.keys()) {
      const path: string[] = [];
      const positions = new Map<string, number>();
      let cursor: string | null = start;
      while (cursor !== null && values.has(cursor)) {
        meter?.treeCycleStep();
        const position = positions.get(cursor);
        if (position !== undefined) {
          cycle = path.slice(position);
          break;
        }
        positions.set(cursor, path.length);
        path.push(cursor);
        cursor = selected(cursor)?.operation.parentNodeId ?? null;
      }
      if (cycle !== undefined) break;
    }
    if (cycle === undefined) break;
    const loser = cycle
      .map((nodeId) => ({ nodeId, placement: selected(nodeId) }))
      .filter(
        (item): item is { nodeId: string; placement: TreePlacement } =>
          item.placement !== undefined,
      )
      .reduce((left, right) =>
        comparePriority(left.placement.priority, right.placement.priority) <= 0 ? left : right,
      );
    selectedIndex.set(loser.nodeId, (selectedIndex.get(loser.nodeId) ?? 0) + 1);
  }
  const resolvedParents = new Map<string, string | null>();
  for (const nodeId of values.keys()) {
    resolvedParents.set(nodeId, selected(nodeId)?.operation.parentNodeId ?? null);
  }
  const orderChildren = (parentNodeId: string | null): string[] => {
    const byAnchor = new Map<string | null, TreePlacement[]>();
    for (const bucket of candidates.values()) {
      for (const placement of bucket) {
        if (placement.operation.parentNodeId !== parentNodeId) continue;
        const anchor = placement.operation.afterPositionId;
        const anchored = byAnchor.get(anchor) ?? [];
        anchored.push(placement);
        byAnchor.set(anchor, anchored);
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
          selected(placement.operation.nodeId)?.operation.id === token &&
          resolvedParents.get(placement.operation.nodeId) === parentNodeId
        ) {
          ordered.push(placement.operation.nodeId);
        }
        visit(token);
        visiting.delete(token);
      }
    };
    visit(null);
    if (parentNodeId === null) {
      // Unreachable, and kept as a floor rather than as live behaviour. selected() runs out of
      // candidates only if the cycle-breaker picks a node's insert as a loser, because a move
      // naming a node must causally depend on that node's insert and priority is height-major,
      // so the insert is always the strictly lowest candidate and always the last fallback; a
      // treeRetract never removes one. But every author who knows a node sees the parent its
      // insert names, so a cycle closed through that edge is author-visible and tree.author-acyclic
      // refuses it. Instrumenting this branch over the whole corpus records no occurrence, and
      // deleting it — or reversing the sort — changes no fixture output.
      const implicit = [...values.keys()]
        .filter((nodeId) => selected(nodeId) === undefined)
        .sort(compareBytes);
      ordered.push(...implicit);
    }
    return ordered;
  };
  const hidden = (nodeId: string): boolean => {
    const seen = new Set<string>();
    let cursor: string | null = nodeId;
    while (cursor !== null && !seen.has(cursor)) {
      if (retracted.has(cursor)) return true;
      seen.add(cursor);
      cursor = resolvedParents.get(cursor) ?? null;
    }
    return false;
  };
  const build = (nodeId: string): unknown => ({
    id: nodeId,
    value: values.get(nodeId),
    children: orderChildren(nodeId)
      .filter((child) => !hidden(child))
      .map(build),
  });
  return {
    kind: "tree",
    roots: orderChildren(null)
      .filter((nodeId) => !hidden(nodeId))
      .map(build),
  };
}

function activeContainersFor(
  scenario: Scenario,
  delivered: readonly LocatedOperation[],
  coverage: RetractionCoverage,
): ReadonlySet<string> {
  const roots = new Map(
    scenario.containers.map((containerId) => [containerId.id, containerId.kind]),
  );
  const creates = new Map<
    string,
    LocatedOperation & { operation: Extract<Operation, { type: "containerCreate" }> }
  >();
  for (const item of delivered) {
    if (item.operation.type === "containerCreate") {
      creates.set(
        item.operation.id,
        item as LocatedOperation & { operation: Extract<Operation, { type: "containerCreate" }> },
      );
    }
  }
  const kinds = new Map(roots);
  for (const [id, { operation }] of creates) kinds.set(id, operation.kind);
  const active = new Set(roots.keys());
  let changed = true;
  while (changed) {
    changed = false;
    for (const [containerId, kind] of kinds) {
      if (!active.has(containerId)) continue;
      const scoped = delivered.filter(
        ({ operation }) => "containerId" in operation && operation.containerId === containerId,
      );
      const materialized = materializedOwnerOperationIds(kind, scoped, coverage);
      for (const [id, create] of creates) {
        if (active.has(id) || !materialized.has(create.operation.owner.operationId)) continue;
        active.add(id);
        changed = true;
      }
    }
  }
  return active;
}

/** Test-oracle state only. Coverage is deliberately absent from the public and wire operation. */
export type RetractionCoverageMutant =
  | "allCausal"
  | "currentState"
  | "directDependencies"
  | "ignoreOrdinals"
  | "winnerOnly";

export function deriveRetractionCoverage(
  scenario: Scenario,
  mutant?: RetractionCoverageMutant,
  delivery: readonly string[] = [],
): ReadonlyMap<string, ReadonlySet<string>> {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const allHeights = heights(definitions);
  const ordered = scenario.groups
    .flatMap((group) =>
      group.operations.map((operation) => ({
        group,
        operation,
        priority: priority(group, operation, allHeights.get(group.id) ?? 0n),
      })),
    )
    .sort((left, right) => comparePriority(left.priority, right.priority));
  const coverage = new Map<string, ReadonlySet<string>>();
  for (const source of ordered) {
    if (source.operation.type !== "setRetract" && source.operation.type !== "mapRetract") continue;
    const cut = new Map<string, Group>();
    const pending =
      mutant === "currentState" ? [...delivery] : [...source.group.dependencyGroupIds];
    while (pending.length > 0) {
      const id = pending.pop()!;
      if (cut.has(id)) continue;
      const group = definitions.get(id);
      if (group === undefined) continue;
      cut.set(id, group);
      if (mutant !== "directDependencies") pending.push(...group.dependencyGroupIds);
    }
    const ordinal = Number(operationOrdinal(source.operation));
    if (ordinal > 0 && mutant !== "ignoreOrdinals" && mutant !== "currentState") {
      cut.set(source.group.id, {
        ...source.group,
        operations: source.group.operations.slice(0, ordinal),
      });
    }
    const visible =
      mutant === "allCausal"
        ? [...cut.values()].flatMap((group) =>
            group.operations.flatMap((operation) =>
              operation.type === "groupVisibilityAssign"
                ? []
                : [
                    {
                      group,
                      operation,
                      priority: priority(group, operation, allHeights.get(group.id) ?? 0n),
                    },
                  ],
            ),
          )
        : visibleOperationsFromGroups(scenario, cut);
    const activeContainers = activeContainersFor(scenario, visible, coverage);
    const active = visible.filter(({ operation }) =>
      operationReferencesAreActive(operation, activeContainers),
    );
    const retracted = new Set<string>();
    if (mutant !== "allCausal") {
      for (const { operation } of active) {
        if (operation.type === "setRetract" || operation.type === "mapRetract") {
          for (const id of coverage.get(operation.id) ?? []) retracted.add(id);
        }
      }
    }
    let covered = active.flatMap(({ operation }) => {
      if (
        source.operation.type === "setRetract" &&
        operation.type === "setAdd" &&
        operation.containerId === source.operation.containerId &&
        canonicalKey(operation.value) === canonicalKey(source.operation.value) &&
        !retracted.has(operation.id)
      ) {
        return [operation.id];
      }
      if (
        source.operation.type === "mapRetract" &&
        operation.type === "mapAssign" &&
        operation.containerId === source.operation.containerId &&
        operation.key === source.operation.key &&
        !retracted.has(operation.id)
      ) {
        return [operation.id];
      }
      return [];
    });
    if (mutant === "winnerOnly" && source.operation.type === "mapRetract") {
      const retraction = source.operation;
      const candidates = active.filter(
        (
          item,
        ): item is LocatedOperation & {
          operation: Extract<Operation, { type: "mapAssign" }>;
        } =>
          item.operation.type === "mapAssign" &&
          item.operation.containerId === retraction.containerId &&
          item.operation.key === retraction.key &&
          !retracted.has(item.operation.id),
      );
      const winner = maxByPriority(candidates);
      covered = winner === undefined ? [] : [winner.operation.id];
    }
    coverage.set(source.operation.id, new Set(covered));
  }
  return coverage;
}

export function evaluateReference(
  scenario: Scenario,
  delivery: readonly string[],
  meter?: ReferenceWorkMeter,
  coverageMutant?: RetractionCoverageMutant,
  textMarkMutant?: TextMarkCoverageMutant,
): Record<string, unknown> {
  const reachable = reachableGroups(scenario, delivery);
  const delivered = visibleOperationsFromGroups(scenario, reachable);
  const allDelivered = locatedOperationsFromGroups(scenario, reachable);
  const coverage = deriveRetractionCoverage(scenario, coverageMutant, delivery);
  const rootContainers = new Map(
    scenario.containers.map((containerId) => [containerId.id, containerId.kind]),
  );
  const creates = new Map<
    string,
    LocatedOperation & { operation: Extract<Operation, { type: "containerCreate" }> }
  >();
  for (const item of delivered) {
    const { operation } = item;
    if (operation.type === "containerCreate") {
      creates.set(
        operation.id,
        item as LocatedOperation & {
          operation: Extract<Operation, { type: "containerCreate" }>;
        },
      );
    }
  }
  const allKinds = new Map(rootContainers);
  for (const [id, { operation }] of creates) allKinds.set(id, operation.kind);
  const activeContainers = new Set(rootContainers.keys());
  let changed = true;
  while (changed) {
    changed = false;
    for (const [containerId, kind] of allKinds) {
      if (!activeContainers.has(containerId)) continue;
      const scoped = delivered.filter(
        ({ operation }) => "containerId" in operation && operation.containerId === containerId,
      );
      const materialized = materializedOwnerOperationIds(kind, scoped, coverage);
      for (const [id, create] of creates) {
        if (activeContainers.has(id) || !materialized.has(create.operation.owner.operationId)) {
          continue;
        }
        activeContainers.add(id);
        changed = true;
      }
    }
  }
  const containers = new Map(rootContainers);
  for (const id of activeContainers) {
    const create = creates.get(id);
    if (create !== undefined) containers.set(id, create.operation.kind);
  }
  const operations = delivered.filter(({ operation }) =>
    operationReferencesAreActive(operation, activeContainers),
  );
  return Object.fromEntries(
    [...containers].map(([id, kind]) => {
      const scoped = operations.filter(
        ({ operation }) => "containerId" in operation && operation.containerId === id,
      );
      const observation =
        kind === "tree"
          ? observeTree(
              scoped,
              meter?.treeContainers === undefined || meter.treeContainers.has(id)
                ? meter
                : undefined,
            )
          : kind === "set"
            ? observeSet(scoped, coverage)
            : kind === "map"
              ? observeMap(scoped, coverage)
              : {
                  register: observeValue,
                  count: observeCount,
                  sequence: observeSequence,
                  text: () =>
                    observeText(
                      scenario,
                      allDelivered.filter(
                        ({ operation }) =>
                          "containerId" in operation && operation.containerId === id,
                      ),
                      scoped,
                      textMarkMutant,
                    ),
                }[kind](scoped);
      return [id, observation];
    }),
  );
}
