import type {
  CanonicalValue,
  Container,
  Group,
  Operation,
  Scenario,
} from "../../src/conformance.js";
import { evaluateReference } from "./reference.js";

const utf8 = new TextEncoder();

function compareUtf8(left: string, right: string): number {
  const leftBytes = utf8.encode(left);
  const rightBytes = utf8.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

function operationOrdinal(operation: Operation): bigint {
  return BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1));
}

function groupHeights(groups: readonly Group[]): ReadonlyMap<string, bigint> {
  const byId = new Map(groups.map((group) => [group.id, group]));
  const result = new Map<string, bigint>();
  const visit = (id: string): bigint => {
    const known = result.get(id);
    if (known !== undefined) return known;
    const group = byId.get(id);
    if (group === undefined) throw new Error(`unknown dependency ${id}`);
    const height = group.dependencyGroupIds.reduce((maximum, dependency) => {
      const candidate = visit(dependency) + 1n;
      return candidate > maximum ? candidate : maximum;
    }, 0n);
    result.set(id, height);
    return height;
  };
  for (const group of groups) visit(group.id);
  return result;
}

function compareOperationPriority(
  left: { group: Group; operation: Operation },
  right: { group: Group; operation: Operation },
  heights: ReadonlyMap<string, bigint>,
): number {
  const leftHeight = heights.get(left.group.id) ?? 0n;
  const rightHeight = heights.get(right.group.id) ?? 0n;
  if (leftHeight !== rightHeight) return leftHeight < rightHeight ? -1 : 1;
  const actorId = compareUtf8(left.group.actorId, right.group.actorId);
  if (actorId !== 0) return actorId;
  const leftCounter = BigInt(left.group.counter);
  const rightCounter = BigInt(right.group.counter);
  if (leftCounter !== rightCounter) return leftCounter < rightCounter ? -1 : 1;
  const leftOrdinal = operationOrdinal(left.operation);
  const rightOrdinal = operationOrdinal(right.operation);
  return leftOrdinal < rightOrdinal ? -1 : leftOrdinal > rightOrdinal ? 1 : 0;
}

function hiddenGroups(groups: readonly Group[]): ReadonlySet<string> {
  const heights = groupHeights(groups);
  const controls = new Map<string, { group: Group; operation: Operation & { visible: boolean } }>();
  for (const group of groups) {
    for (const operation of group.operations) {
      if (operation.type !== "groupVisibilityAssign") continue;
      const candidate = { group, operation };
      const previous = controls.get(operation.groupId);
      if (previous === undefined || compareOperationPriority(candidate, previous, heights) > 0) {
        controls.set(operation.groupId, candidate);
      }
    }
  }
  return new Set(
    [...controls].flatMap(([groupId, { operation }]) => (operation.visible ? [] : [groupId])),
  );
}

function dependsOn(groups: ReadonlyMap<string, Group>, source: string, groupId: string): boolean {
  if (source === groupId) return true;
  const seen = new Set<string>();
  const visit = (id: string): boolean => {
    if (id === groupId) return true;
    if (seen.has(id)) return false;
    seen.add(id);
    return groups.get(id)?.dependencyGroupIds.some(visit) ?? false;
  };
  return visit(source);
}

function maximalFrontier(groups: ReadonlyMap<string, Group>): string[] {
  return [...groups.keys()]
    .filter(
      (candidate) =>
        ![...groups.keys()].some(
          (other) => other !== candidate && dependsOn(groups, other, candidate),
        ),
    )
    .sort(compareUtf8);
}

function closure(groups: ReadonlyMap<string, Group>, frontier: readonly string[]): Group[] {
  const included = new Set<string>();
  const visit = (id: string): void => {
    if (included.has(id)) return;
    const group = groups.get(id);
    if (group === undefined) throw new Error(`frontier names unknown group ${id}`);
    for (const dependency of group.dependencyGroupIds) visit(dependency);
    included.add(id);
  };
  for (const id of frontier) visit(id);
  return [...groups.values()].filter((group) => included.has(group.id));
}

function materialize(
  containers: readonly Container[],
  groups: readonly Group[],
): Record<string, unknown> {
  const scenario: Scenario = {
    format: "convex-crdt-scenario/v1",
    law: "test.authoring",
    name: "test-only authoring view",
    epoch: groups[0]?.epoch ?? "1",
    containers: [...containers],
    groups: [...groups],
    deliveries: [groups.map(({ id }) => id)],
    prefixes: [],
    expected: {},
  };
  return evaluateReference(scenario, scenario.deliveries[0]!);
}

function selectedPlacement(
  groups: readonly Group[],
  containerId: string,
  identity: string,
  kinds: readonly ("sequenceInsert" | "sequenceMove" | "treeInsert" | "treeMove")[],
): string {
  const hidden = hiddenGroups(groups);
  const heights = groupHeights(groups);
  const candidates: { group: Group; operation: Operation }[] = [];
  for (const group of groups) {
    if (hidden.has(group.id)) continue;
    for (const operation of group.operations) {
      if (!("containerId" in operation) || operation.containerId !== containerId) continue;
      if (
        (operation.type === "sequenceInsert" || operation.type === "sequenceMove") &&
        kinds.includes(operation.type) &&
        operation.elementId === identity
      ) {
        candidates.push({ group, operation });
      }
      if (
        (operation.type === "treeInsert" || operation.type === "treeMove") &&
        kinds.includes(operation.type) &&
        operation.nodeId === identity
      ) {
        candidates.push({ group, operation });
      }
    }
  }
  const selected = candidates.reduce<{ group: Group; operation: Operation } | undefined>(
    (winner, candidate) => {
      if (winner === undefined || compareOperationPriority(candidate, winner, heights) > 0) {
        return candidate;
      }
      return winner;
    },
    undefined,
  );
  if (selected === undefined) throw new TypeError(`identity ${identity} has no placement`);
  return selected.operation.id;
}

export type SequenceCursor = Readonly<{ containerId: string; afterPositionId: string | null }>;
export type TextCursor = Readonly<{ containerId: string; afterScalarId: string | null }>;
export type TextRange = Readonly<{ containerId: string; scalarIds: readonly string[] }>;
export type TreeCursor = Readonly<{
  containerId: string;
  parentNodeId: string | null;
  afterPositionId: string | null;
}>;

type DurableAuthoringState = {
  nextCounter: string;
  known: Group[];
  reserved: string[];
  committed: string[];
  undo: string[];
  redo: string[];
};

export type AuthoringState = {
  nextCounter: string;
  frontier: string[];
  groups: Group[];
  gaps: string[];
  undo: string[];
  redo: string[];
};

export class TestAuthoringSubject {
  readonly #known: Map<string, Group>;
  readonly #reserved: Set<string>;
  readonly #committed: Set<string>;
  #nextCounter: bigint;
  #undo: string[];
  #redo: string[];

  constructor(
    readonly actorId: string,
    readonly epoch: string,
    readonly containers: readonly Container[],
    initialGroups: readonly Group[] = [],
    durable?: DurableAuthoringState,
  ) {
    this.#known = new Map((durable?.known ?? initialGroups).map((group) => [group.id, group]));
    this.#reserved = new Set(durable?.reserved);
    this.#committed = new Set(durable?.committed);
    this.#undo = [...(durable?.undo ?? [])];
    this.#redo = [...(durable?.redo ?? [])];
    const authoredMaximum = [...this.#known.values()]
      .filter((group) => group.actorId === actorId && group.epoch === epoch)
      .reduce((maximum, group) => {
        const counter = BigInt(group.counter);
        return counter > maximum ? counter : maximum;
      }, 0n);
    this.#nextCounter = durable ? BigInt(durable.nextCounter) : authoredMaximum + 1n;
  }

  ingest(group: Group): void {
    if (group.epoch !== this.epoch) throw new TypeError("cannot ingest another epoch");
    this.#known.set(group.id, structuredClone(group));
  }

  begin(): TestAuthoringTransaction {
    const reservation = this.#reserve();
    return new TestAuthoringTransaction(this, reservation);
  }

  undo(): Group | null {
    const groupId = this.#undo.pop();
    if (groupId === undefined) return null;
    const group = this.#visibility(groupId, false);
    this.#redo.push(groupId);
    return group;
  }

  redo(): Group | null {
    const groupId = this.#redo.pop();
    if (groupId === undefined) return null;
    const group = this.#visibility(groupId, true);
    this.#undo.push(groupId);
    return group;
  }

  reopen(): TestAuthoringSubject {
    return new TestAuthoringSubject(this.actorId, this.epoch, this.containers, [], {
      nextCounter: this.#nextCounter.toString(),
      known: structuredClone([...this.#known.values()]),
      reserved: [...this.#reserved],
      committed: [...this.#committed],
      undo: [...this.#undo],
      redo: [...this.#redo],
    });
  }

  state(): AuthoringState {
    const counters = [...this.#reserved].sort((left, right) => {
      const leftValue = BigInt(left);
      const rightValue = BigInt(right);
      return leftValue < rightValue ? -1 : leftValue > rightValue ? 1 : 0;
    });
    return {
      nextCounter: this.#nextCounter.toString(),
      frontier: maximalFrontier(this.#known),
      groups: structuredClone([...this.#known.values()]),
      gaps: counters.filter((counter) => !this.#committed.has(counter)),
      undo: [...this.#undo],
      redo: [...this.#redo],
    };
  }

  reserveForTransaction(): {
    counter: string;
    dependencyGroupIds: string[];
    snapshot: Group[];
  } {
    return this.#reserve();
  }

  commitOrdinary(group: Group, counter: string): void {
    this.#known.set(group.id, structuredClone(group));
    this.#committed.add(counter);
    this.#undo.push(group.id);
    this.#redo = [];
  }

  #reserve(): { counter: string; dependencyGroupIds: string[]; snapshot: Group[] } {
    const counter = this.#nextCounter.toString();
    this.#nextCounter += 1n;
    this.#reserved.add(counter);
    const dependencyGroupIds = maximalFrontier(this.#known);
    return { counter, dependencyGroupIds, snapshot: closure(this.#known, dependencyGroupIds) };
  }

  #visibility(groupId: string, visible: boolean): Group {
    const { counter, dependencyGroupIds } = this.#reserve();
    const group: Group = {
      id: `${this.actorId}:${counter}`,
      actorId: this.actorId,
      counter,
      epoch: this.epoch,
      dependencyGroupIds,
      operations: [
        {
          type: "groupVisibilityAssign",
          id: `${this.actorId}:${counter}:0`,
          groupId,
          visible,
        },
      ],
    };
    this.#known.set(group.id, structuredClone(group));
    this.#committed.add(counter);
    return group;
  }
}

type Reservation = ReturnType<TestAuthoringSubject["reserveForTransaction"]>;

type ObservedSequence = {
  kind: "sequence";
  elements: { id: string; value: CanonicalValue }[];
};
type ObservedText = { kind: "text"; text: string; scalars: string[]; marks: unknown[] };
type ObservedTreeNode = { id: string; value: CanonicalValue; children: ObservedTreeNode[] };
type ObservedTree = { kind: "tree"; roots: ObservedTreeNode[] };

export class TestAuthoringTransaction {
  readonly #operations: Operation[] = [];
  #closed = false;
  #failure: string | undefined;

  constructor(
    private readonly subject: TestAuthoringSubject,
    private readonly reservation: Reservation,
  ) {}

  registerAssign(containerId: string, value: CanonicalValue): void {
    this.#append({ type: "registerAssign", id: this.#nextId(), containerId, value });
  }

  countAdd(containerId: string, delta: string): void {
    this.#append({ type: "countAdd", id: this.#nextId(), containerId, delta });
  }

  setAdd(containerId: string, value: CanonicalValue): void {
    this.#append({ type: "setAdd", id: this.#nextId(), containerId, value });
  }

  setRetract(containerId: string, value: CanonicalValue): void {
    this.#append({ type: "setRetract", id: this.#nextId(), containerId, value });
  }

  mapAssign(containerId: string, key: string, value: CanonicalValue): void {
    this.#append({ type: "mapAssign", id: this.#nextId(), containerId, key, value });
  }

  mapRetract(containerId: string, key: string): void {
    this.#append({ type: "mapRetract", id: this.#nextId(), containerId, key });
  }

  sequenceCursor(containerId: string, index: number): SequenceCursor {
    this.#requireOpen();
    const observation = this.#observation()[containerId] as ObservedSequence | undefined;
    if (observation?.kind !== "sequence") return this.#poison(`${containerId} is not a sequence`);
    if (!Number.isInteger(index) || index < 0 || index > observation.elements.length) {
      return this.#poison(`sequence cursor ${index} is out of range`);
    }
    if (index === 0) return { containerId, afterPositionId: null };
    const elementId = observation.elements[index - 1]!.id;
    return {
      containerId,
      afterPositionId: selectedPlacement(this.#viewGroups(), containerId, elementId, [
        "sequenceInsert",
        "sequenceMove",
      ]),
    };
  }

  sequenceInsert(cursor: SequenceCursor, value: CanonicalValue): void {
    const id = this.#nextId();
    this.#append({
      type: "sequenceInsert",
      id,
      containerId: cursor.containerId,
      elementId: id,
      afterPositionId: cursor.afterPositionId,
      value,
    });
  }

  sequenceMove(cursor: SequenceCursor, elementId: string): void {
    this.#append({
      type: "sequenceMove",
      id: this.#nextId(),
      containerId: cursor.containerId,
      elementId,
      afterPositionId: cursor.afterPositionId,
    });
  }

  sequenceRetract(containerId: string, elementId: string): void {
    this.#append({ type: "sequenceRetract", id: this.#nextId(), containerId, elementId });
  }

  textCursor(containerId: string, index: number): TextCursor {
    this.#requireOpen();
    const observation = this.#observation()[containerId] as ObservedText | undefined;
    if (observation?.kind !== "text") return this.#poison(`${containerId} is not text`);
    if (!Number.isInteger(index) || index < 0 || index > observation.scalars.length) {
      return this.#poison(`text cursor ${index} is out of range`);
    }
    return {
      containerId,
      afterScalarId: index === 0 ? null : observation.scalars[index - 1]!,
    };
  }

  textRange(containerId: string, start: number, end: number): TextRange {
    this.#requireOpen();
    const observation = this.#observation()[containerId] as ObservedText | undefined;
    if (observation?.kind !== "text") return this.#poison(`${containerId} is not text`);
    if (
      !Number.isInteger(start) ||
      !Number.isInteger(end) ||
      start < 0 ||
      end < start ||
      end > observation.scalars.length
    ) {
      return this.#poison(`text range [${start}, ${end}) is out of range`);
    }
    return { containerId, scalarIds: observation.scalars.slice(start, end) };
  }

  textInsert(cursor: TextCursor, text: string): void {
    this.#append({
      type: "textInsert",
      id: this.#nextId(),
      containerId: cursor.containerId,
      afterScalarId: cursor.afterScalarId,
      text,
    });
  }

  textRetract(range: TextRange): void {
    this.#append({
      type: "textRetract",
      id: this.#nextId(),
      containerId: range.containerId,
      scalarIds: [...range.scalarIds],
    });
  }

  textMarkAssign(range: TextRange, key: string, value: CanonicalValue): void {
    this.#append({
      type: "textMarkAssign",
      id: this.#nextId(),
      containerId: range.containerId,
      scalarIds: [...range.scalarIds],
      key,
      value,
    });
  }

  textMarkRetract(range: TextRange, key: string): void {
    this.#append({
      type: "textMarkRetract",
      id: this.#nextId(),
      containerId: range.containerId,
      scalarIds: [...range.scalarIds],
      key,
    });
  }

  treeCursor(containerId: string, parentNodeId: string | null, index: number): TreeCursor {
    this.#requireOpen();
    const observation = this.#observation()[containerId] as ObservedTree | undefined;
    if (observation?.kind !== "tree") return this.#poison(`${containerId} is not a tree`);
    const children =
      parentNodeId === null
        ? observation.roots
        : this.#findTreeNode(observation, parentNodeId)?.children;
    if (children === undefined)
      return this.#poison(`tree parentNodeId ${parentNodeId} is not visible`);
    if (!Number.isInteger(index) || index < 0 || index > children.length) {
      return this.#poison(`tree cursor ${index} is out of range`);
    }
    if (index === 0) return { containerId, parentNodeId, afterPositionId: null };
    return {
      containerId,
      parentNodeId,
      afterPositionId: selectedPlacement(this.#viewGroups(), containerId, children[index - 1]!.id, [
        "treeInsert",
        "treeMove",
      ]),
    };
  }

  treeInsert(cursor: TreeCursor, value: CanonicalValue): void {
    const id = this.#nextId();
    this.#append({
      type: "treeInsert",
      id,
      containerId: cursor.containerId,
      nodeId: id,
      parentNodeId: cursor.parentNodeId,
      afterPositionId: cursor.afterPositionId,
      value,
    });
  }

  treeMove(cursor: TreeCursor, nodeId: string): void {
    this.#requireOpen();
    const parents = this.#treeParents(cursor.containerId);
    if (!parents.has(nodeId)) return this.#poison(`tree nodeId ${nodeId} is not visible`);
    if (cursor.parentNodeId !== null && !parents.has(cursor.parentNodeId)) {
      return this.#poison(`tree parentNodeId ${cursor.parentNodeId} is not visible`);
    }
    let ancestor = cursor.parentNodeId;
    while (ancestor !== null) {
      if (ancestor === nodeId) return this.#poison(`tree move of ${nodeId} creates a known cycle`);
      ancestor = parents.get(ancestor) ?? null;
    }
    this.#append({
      type: "treeMove",
      id: this.#nextId(),
      containerId: cursor.containerId,
      nodeId,
      parentNodeId: cursor.parentNodeId,
      afterPositionId: cursor.afterPositionId,
    });
  }

  treeRetract(containerId: string, nodeId: string): void {
    this.#append({ type: "treeRetract", id: this.#nextId(), containerId, nodeId });
  }

  abort(): void {
    this.#requireOpen();
    this.#closed = true;
  }

  commit(): Group {
    this.#requireOpen();
    if (this.#operations.length === 0) return this.#poison("an authored group cannot be empty");
    this.#closed = true;
    const group: Group = {
      id: `${this.subject.actorId}:${this.reservation.counter}`,
      actorId: this.subject.actorId,
      counter: this.reservation.counter,
      epoch: this.subject.epoch,
      dependencyGroupIds: [...this.reservation.dependencyGroupIds],
      operations: structuredClone(this.#operations),
    };
    this.subject.commitOrdinary(group, this.reservation.counter);
    return group;
  }

  #nextId(): string {
    return `${this.subject.actorId}:${this.reservation.counter}:${this.#operations.length}`;
  }

  #append(operation: Operation): void {
    this.#requireOpen();
    this.#operations.push(operation);
  }

  #requireOpen(): void {
    if (this.#failure !== undefined) throw new TypeError(this.#failure);
    if (this.#closed) throw new TypeError("authoring transaction is closed");
  }

  #poison(message: string): never {
    this.#failure = message;
    this.#closed = true;
    throw new TypeError(message);
  }

  #viewGroups(): Group[] {
    if (this.#operations.length === 0) return this.reservation.snapshot;
    return [
      ...this.reservation.snapshot,
      {
        id: `${this.subject.actorId}:${this.reservation.counter}`,
        actorId: this.subject.actorId,
        counter: this.reservation.counter,
        epoch: this.subject.epoch,
        dependencyGroupIds: [...this.reservation.dependencyGroupIds],
        operations: structuredClone(this.#operations),
      },
    ];
  }

  #observation(): Record<string, unknown> {
    return materialize(this.subject.containers, this.#viewGroups());
  }

  #findTreeNode(tree: ObservedTree, groupId: string): ObservedTreeNode | undefined {
    const visit = (nodes: readonly ObservedTreeNode[]): ObservedTreeNode | undefined => {
      for (const nodeId of nodes) {
        if (nodeId.id === groupId) return nodeId;
        const nested = visit(nodeId.children);
        if (nested !== undefined) return nested;
      }
      return undefined;
    };
    return visit(tree.roots);
  }

  #treeParents(containerId: string): Map<string, string | null> {
    const observation = this.#observation()[containerId] as ObservedTree | undefined;
    if (observation?.kind !== "tree") return this.#poison(`${containerId} is not a tree`);
    const parents = new Map<string, string | null>();
    const visit = (nodes: readonly ObservedTreeNode[], parentNodeId: string | null): void => {
      for (const nodeId of nodes) {
        parents.set(nodeId.id, parentNodeId);
        visit(nodeId.children, nodeId.id);
      }
    };
    visit(observation.roots, null);
    return parents;
  }
}
