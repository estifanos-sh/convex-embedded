/**
 * Semantic admission: whether a set of authored groups is admissible at all.
 *
 * This runs before merge and answers a different question. Merge asks what a legal history means;
 * this asks whether the history is legal — every identity it names exists, is the right kind, and
 * was visible to the author who named it. A group that fails here is refused whole, so a partial
 * application can never leave state no author intended.
 */

import {
  heights,
  visibleOperationsFromGroups,
  type Container,
  type CrdtScalar,
  type Group,
  type Operation,
} from "./merge.js";
import { activeContainers, deriveCoverage } from "./state.js";
import { authorView, textTopology } from "./text.js";

export type SemanticCode =
  | "emptyGroup"
  | "mixedVisibilityGroup"
  | "actorChain"
  | "selfDependency"
  | "dependencyCycle"
  | "unknownDependency"
  | "rootOperationAlias"
  | "containerKindMismatch"
  | "crossActorVisibility"
  | "noncausalReference"
  | "referenceKindMismatch"
  | "unknownReference"
  | "crossContainerReference"
  | "ownerInvalid"
  | "ownerPathMismatch"
  | "ownerNotUnique"
  | "ownershipCycle"
  | "targetNotLive"
  | "structuralIdentityNotLive"
  | "scalarOutOfRange"
  | "invalidTextMarkRange"
  | "authorTreeCycle";

export type SemanticResult = { status: "ok" } | { status: "rejected"; code: SemanticCode };

class Rejected extends Error {
  constructor(readonly code: SemanticCode) {
    super(code);
  }
}

function reject(code: SemanticCode): never {
  throw new Rejected(code);
}

const field = <T>(operation: Operation, name: string): T => operation[name] as T;

const OWNED_VALUE_OPERATIONS = new Set([
  "registerAssign",
  "setAdd",
  "mapAssign",
  "sequenceInsert",
  "treeInsert",
]);

const KIND_OPERATIONS: Record<string, string> = {
  registerAssign: "register",
  countAdd: "count",
  setAdd: "set",
  setRetract: "set",
  mapAssign: "map",
  mapRetract: "map",
  sequenceInsert: "sequence",
  sequenceMove: "sequence",
  sequenceRetract: "sequence",
  textInsert: "text",
  textRetract: "text",
  textMarkAssign: "text",
  textMarkRetract: "text",
  treeInsert: "tree",
  treeMove: "tree",
  treeRetract: "tree",
};

/** V1 caps a scalar offset at 32,767, so one insertion carries at most that many scalars. */
const MAX_SCALAR_OFFSET = 32_767;

type Scenario = {
  readonly epoch: string;
  readonly containers: readonly Container[];
  readonly groups: readonly Group[];
};

const scalarOwner = (scalarId: string): string => scalarId.slice(0, scalarId.lastIndexOf("/"));

export function validate(scenario: Scenario): SemanticResult {
  try {
    check(scenario);
    return { status: "ok" };
  } catch (error) {
    if (error instanceof Rejected) return { status: "rejected", code: error.code };
    throw error;
  }
}

function check(scenario: Scenario): void {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const rootKinds = new Map(scenario.containers.map((c) => [c.id, c.kind as string]));
  const operations = new Map<string, { group: Group; operation: Operation; ordinal: number }>();

  for (const group of scenario.groups) {
    if (group.operations.length === 0) reject("emptyGroup");
    const controls = group.operations.filter((o) => o.type === "groupVisibilityAssign");
    // A control group is one operation and nothing else: mixing them would make one atomic unit
    // both author content and adjudicate other content's visibility.
    if (controls.length > 0 && (controls.length !== 1 || group.operations.length !== 1)) {
      reject("mixedVisibilityGroup");
    }
    group.operations.forEach((operation, ordinal) => {
      if (rootKinds.has(operation.id)) reject("rootOperationAlias");
      operations.set(operation.id, { group, operation, ordinal });
    });
  }

  for (const group of scenario.groups) {
    for (const dependency of group.dependencyGroupIds) {
      if (dependency === group.id) reject("selfDependency");
      if (!definitions.has(dependency)) reject("unknownDependency");
    }
  }
  try {
    heights(definitions);
  } catch {
    reject("dependencyCycle");
  }

  // An actor's history is linear, so a group must causally follow its own predecessor.
  const byActor = new Map<string, Group[]>();
  for (const group of scenario.groups) {
    const bucket = byActor.get(group.actorId) ?? [];
    bucket.push(group);
    byActor.set(group.actorId, bucket);
  }
  for (const bucket of byActor.values()) {
    bucket.sort((left, right) => (BigInt(left.counter) < BigInt(right.counter) ? -1 : 1));
    for (let index = 1; index < bucket.length; index += 1) {
      const previous = bucket[index - 1]!;
      if (!dependsOn(bucket[index]!, previous.id, definitions)) reject("actorChain");
    }
  }

  const dependencyClosure = new Map<string, Set<string>>();
  const closure = (group: Group): Set<string> => {
    const existing = dependencyClosure.get(group.id);
    if (existing !== undefined) return existing;
    const result = new Set<string>();
    const pending = [...group.dependencyGroupIds];
    while (pending.length > 0) {
      const id = pending.pop()!;
      if (result.has(id)) continue;
      result.add(id);
      pending.push(...(definitions.get(id)?.dependencyGroupIds ?? []));
    }
    dependencyClosure.set(group.id, result);
    return result;
  };

  const known = (source: { group: Group; ordinal: number }, targetId: string): boolean => {
    const target = operations.get(targetId);
    if (target === undefined) return false;
    if (target.group.id === source.group.id) return target.ordinal < source.ordinal;
    return closure(source.group).has(target.group.id);
  };

  for (const group of scenario.groups) {
    for (const operation of group.operations) {
      if (operation.type !== "groupVisibilityAssign") continue;
      const targetId = field<string>(operation, "groupId");
      const target = definitions.get(targetId);
      if (target === undefined) reject("unknownReference");
      if (target.operations.every((o) => o.type === "groupVisibilityAssign")) {
        reject("referenceKindMismatch");
      }
      if (target.actorId !== group.actorId) reject("crossActorVisibility");
      if (!dependsOn(group, targetId, definitions)) reject("noncausalReference");
    }
  }

  checkReferences(scenario, operations, rootKinds, known);
}

const dependsOn = (
  group: Group,
  targetId: string,
  definitions: ReadonlyMap<string, Group>,
): boolean => {
  const seen = new Set<string>();
  const pending = [...group.dependencyGroupIds];
  while (pending.length > 0) {
    const id = pending.pop()!;
    if (id === targetId) return true;
    if (seen.has(id)) continue;
    seen.add(id);
    pending.push(...(definitions.get(id)?.dependencyGroupIds ?? []));
  }
  return false;
};

export { reject, field, OWNED_VALUE_OPERATIONS, KIND_OPERATIONS, MAX_SCALAR_OFFSET, scalarOwner };
export type { Scenario };

function checkReferences(
  scenario: Scenario,
  operations: ReadonlyMap<string, { group: Group; operation: Operation; ordinal: number }>,
  rootKinds: ReadonlyMap<string, string>,
  known: (source: { group: Group; ordinal: number }, targetId: string) => boolean,
): void {
  const kinds = new Map(rootKinds);
  for (const { operation } of operations.values()) {
    if (operation.type === "containerCreate") kinds.set(operation.id, field(operation, "kind"));
  }

  const reference = (
    source: { group: Group; ordinal: number; operation: Operation },
    id: string,
  ): { group: Group; operation: Operation; ordinal: number } => {
    const target = operations.get(id);
    if (target === undefined) reject("unknownReference");
    if (!known(source, id)) reject("noncausalReference");
    return target;
  };

  const sameContainer = (
    source: { operation: Operation },
    target: { operation: Operation },
  ): void => {
    if (
      field<string>(target.operation, "containerId") !==
      field<string>(source.operation, "containerId")
    ) {
      reject("crossContainerReference");
    }
  };

  for (const source of operations.values()) {
    const { operation } = source;
    if (operation.type === "groupVisibilityAssign" || operation.type === "containerCreate")
      continue;

    const containerId = field<string>(operation, "containerId");
    const kind = kinds.get(containerId);
    if (kind === undefined) {
      // The same split the ownership pass makes: an id naming a real operation of another kind is
      // a kind mismatch, and only an id naming nothing at all is unknown.
      reject(operations.has(containerId) ? "referenceKindMismatch" : "unknownReference");
    }
    const expected = KIND_OPERATIONS[operation.type];
    if (expected !== undefined && kind !== expected) reject("containerKindMismatch");

    switch (operation.type) {
      case "sequenceMove":
      case "sequenceRetract": {
        const target = reference(source, field(operation, "elementId"));
        sameContainer(source, target);
        if (target.operation.type !== "sequenceInsert") reject("referenceKindMismatch");
        break;
      }
      case "treeMove":
      case "treeRetract": {
        const target = reference(source, field(operation, "nodeId"));
        sameContainer(source, target);
        if (target.operation.type !== "treeInsert") reject("referenceKindMismatch");
        break;
      }
      default:
        break;
    }

    if (operation.type === "treeInsert" || operation.type === "treeMove") {
      const parent = field<string | null>(operation, "parentNodeId");
      if (parent !== null) {
        const target = reference(source, parent);
        sameContainer(source, target);
        if (target.operation.type !== "treeInsert") reject("referenceKindMismatch");
      }
      const anchor = field<string | null>(operation, "afterPositionId");
      if (anchor !== null) {
        const target = reference(source, anchor);
        sameContainer(source, target);
        if (target.operation.type !== "treeInsert" && target.operation.type !== "treeMove") {
          reject("referenceKindMismatch");
        }
        if (field<string | null>(target.operation, "parentNodeId") !== parent) {
          reject("crossContainerReference");
        }
      }
    }

    if (operation.type === "sequenceInsert" || operation.type === "sequenceMove") {
      const anchor = field<string | null>(operation, "afterPositionId");
      if (anchor !== null) {
        const target = reference(source, anchor);
        sameContainer(source, target);
        if (
          target.operation.type !== "sequenceInsert" &&
          target.operation.type !== "sequenceMove"
        ) {
          reject("referenceKindMismatch");
        }
      }
    }

    if (operation.type === "textInsert") {
      const anchor = field<string | null>(operation, "afterScalarId");
      if (anchor !== null) requireScalar(source, anchor, reference, sameContainer);
    }
    if (
      operation.type === "textRetract" ||
      operation.type === "textMarkAssign" ||
      operation.type === "textMarkRetract"
    ) {
      for (const scalar of field<readonly string[]>(operation, "scalarIds")) {
        requireScalar(source, scalar, reference, sameContainer);
      }
    }
  }

  checkOwnership(scenario, operations, rootKinds);
}

const requireScalar = (
  source: { group: Group; ordinal: number; operation: Operation },
  scalarId: string,
  reference: (
    source: { group: Group; ordinal: number; operation: Operation },
    id: string,
  ) => { group: Group; operation: Operation; ordinal: number },
  sameContainer: (a: { operation: Operation }, b: { operation: Operation }) => void,
): void => {
  const target = reference(source, scalarOwner(scalarId));
  sameContainer(source, target);
  if (target.operation.type !== "textInsert") reject("referenceKindMismatch");
  const offset = Number(scalarId.slice(scalarId.lastIndexOf("/") + 1));
  const length = [...field<string>(target.operation, "text")].length;
  if (offset > MAX_SCALAR_OFFSET) reject("scalarOutOfRange");
  if (offset >= length) reject("scalarOutOfRange");
};

const valueAtPath = (
  value: CrdtScalar | undefined,
  path: readonly unknown[],
): CrdtScalar | undefined => {
  let cursor = value;
  for (const rawStep of path) {
    if (cursor === undefined) return undefined;
    const step = rawStep as { key?: string; index?: number };
    if (step.key !== undefined) {
      if (cursor.type !== "object") return undefined;
      cursor = cursor.entries.find((entry) => entry.key === step.key)?.value;
      continue;
    }
    if (step.index !== undefined) {
      if (cursor.type !== "array") return undefined;
      cursor = cursor.items[step.index];
      continue;
    }
    return undefined;
  }
  return cursor;
};

function checkOwnership(
  scenario: Scenario,
  operations: ReadonlyMap<string, { group: Group; operation: Operation; ordinal: number }>,
  rootKinds: ReadonlyMap<string, string>,
): void {
  const occurrences = new Map<string, { source: Operation }[]>();
  const collect = (source: Operation, value: CrdtScalar | undefined): void => {
    if (value === undefined) return;
    if (value.type === "container") {
      const bucket = occurrences.get(value.containerId) ?? [];
      bucket.push({ source });
      occurrences.set(value.containerId, bucket);
      return;
    }
    if (value.type === "array") for (const item of value.items) collect(source, item);
    if (value.type === "object") for (const entry of value.entries) collect(source, entry.value);
  };
  for (const { operation } of operations.values()) {
    collect(operation, field<CrdtScalar | undefined>(operation, "value"));
  }

  const ownership = new Map<string, string>();
  for (const { operation } of operations.values()) {
    if (operation.type !== "containerCreate") continue;
    const owner = field<{ operationId: string; path: readonly unknown[] }>(operation, "owner");
    const ownerOperation = operations.get(owner.operationId);
    if (ownerOperation === undefined) reject("ownerInvalid");
    if (!OWNED_VALUE_OPERATIONS.has(ownerOperation.operation.type)) reject("ownerInvalid");
    const published = occurrences.get(operation.id) ?? [];
    // Exactly one publication, in the creating group: zero leaves the container unreachable and
    // more than one would alias a single owned container into two places.
    if (published.length !== 1) reject("ownerNotUnique");
    if (published[0]!.source.id !== owner.operationId) reject("ownerPathMismatch");
    // The path is where inside the owner's value the reference sits. Naming the right operation is
    // not enough: a container is owned by one exact position, so a path that resolves elsewhere —
    // or nowhere — leaves the ownership ambiguous rather than merely misdescribed.
    const at = valueAtPath(
      field<CrdtScalar | undefined>(ownerOperation.operation, "value"),
      owner.path,
    );
    if (at === undefined || at.type !== "container" || at.containerId !== operation.id) {
      reject("ownerPathMismatch");
    }
    ownership.set(operation.id, field<string>(ownerOperation.operation, "containerId"));
  }

  for (const child of ownership.keys()) {
    const seen = new Set<string>();
    let cursor: string | undefined = child;
    while (cursor !== undefined && ownership.has(cursor)) {
      if (seen.has(cursor)) reject("ownershipCycle");
      seen.add(cursor);
      cursor = ownership.get(cursor);
    }
  }

  for (const [id] of occurrences) {
    if (rootKinds.has(id)) reject("referenceKindMismatch");
    const creator = operations.get(id);
    if (creator === undefined) reject("unknownReference");
    if (creator.operation.type !== "containerCreate") reject("referenceKindMismatch");
  }

  requireLiveTargets(scenario, operations, rootKinds, ownership);
  requireLiveStructuralIdentities(scenario, operations);
  requireContiguousMarkRanges(scenario, operations);
  requireAuthorAcyclicTrees(scenario);
}

/**
 * A group may not author a move whose cycle its own author could see.
 *
 * Concurrent moves can still form a cycle, and merge breaks those by demoting the weakest placement
 * — that is unavoidable, because neither author knew. A cycle visible to one author is different:
 * nothing was concurrent about it, so it is refused rather than resolved.
 */
function requireAuthorAcyclicTrees(scenario: Scenario): void {
  const heightOf = heights(new Map(scenario.groups.map((group) => [group.id, group])));
  for (const group of scenario.groups) {
    const placements = group.operations.filter(
      (operation) => operation.type === "treeInsert" || operation.type === "treeMove",
    );
    if (placements.length === 0) continue;

    const located = {
      group,
      operation: group.operations[0]!,
      priority: [heightOf.get(group.id) ?? 0n, group.actorId, BigInt(group.counter), 0n] as const,
    };
    const parents = new Map<string, string | null>();
    for (const item of authorView(scenario, located as never)) {
      if (item.operation.type !== "treeInsert" && item.operation.type !== "treeMove") continue;
      parents.set(
        field<string>(item.operation, "nodeId"),
        field<string | null>(item.operation, "parentNodeId"),
      );
    }
    for (const operation of placements) {
      const node = field<string>(operation, "nodeId");
      parents.set(node, field<string | null>(operation, "parentNodeId"));
      const seen = new Set<string>();
      let cursor: string | null | undefined = node;
      while (cursor !== null && cursor !== undefined) {
        if (seen.has(cursor)) reject("authorTreeCycle");
        seen.add(cursor);
        cursor = parents.get(cursor) ?? null;
      }
    }
  }
}

/**
 * A mark covers one unbroken run of the scalars its author could see.
 *
 * Skipping a scalar the author was looking at would make the mark's own boundaries meaningless:
 * expansion is defined by what sits immediately outside the run, and a run with a hole has two
 * insides. Scalars the author had retracted are not part of the run and do not break it.
 */
function requireContiguousMarkRanges(
  scenario: Scenario,
  operations: ReadonlyMap<string, { group: Group; operation: Operation; ordinal: number }>,
): void {
  const heightOf = heights(new Map(scenario.groups.map((group) => [group.id, group])));
  for (const source of operations.values()) {
    const { operation } = source;
    if (operation.type !== "textMarkAssign" && operation.type !== "textMarkRetract") continue;
    const scalarIds = field<readonly string[]>(operation, "scalarIds");
    if (scalarIds.length === 0) reject("invalidTextMarkRange");
    if (new Set(scalarIds).size !== scalarIds.length) reject("invalidTextMarkRange");

    const located = {
      group: source.group,
      operation,
      priority: [
        heightOf.get(source.group.id) ?? 0n,
        source.group.actorId,
        BigInt(source.group.counter),
        BigInt(source.ordinal),
      ] as const,
    };
    const view = authorView(scenario, located as never);
    const retracted = new Set(
      view.flatMap((item) =>
        item.operation.type === "textRetract" ? field<string[]>(item.operation, "scalarIds") : [],
      ),
    );
    const visible = textTopology(view)
      .filter((scalar) => !retracted.has(scalar.id))
      .map((scalar) => scalar.id);
    const indexes = scalarIds.map((id) => visible.indexOf(id));
    if (indexes.some((index) => index < 0)) reject("invalidTextMarkRange");
    for (let at = 1; at < indexes.length; at += 1) {
      if (indexes[at]! !== indexes[at - 1]! + 1) reject("invalidTextMarkRange");
    }
  }
}

/**
 * A move or retraction must name an identity its author still saw.
 *
 * Retraction is the one transition that cannot be undone by a later move: once an author has seen
 * an element or node retracted, addressing it again is addressing something that is gone. The
 * author's own earlier operations count, so a group cannot retract and then move the same node.
 */
function requireLiveStructuralIdentities(
  scenario: Scenario,
  operations: ReadonlyMap<string, { group: Group; operation: Operation; ordinal: number }>,
): void {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const closureOf = (group: Group): Set<string> => {
    const result = new Set<string>();
    const pending = [...group.dependencyGroupIds];
    while (pending.length > 0) {
      const id = pending.pop()!;
      if (result.has(id)) continue;
      result.add(id);
      pending.push(...(definitions.get(id)?.dependencyGroupIds ?? []));
    }
    return result;
  };

  for (const source of operations.values()) {
    const naming =
      source.operation.type === "sequenceMove" || source.operation.type === "sequenceRetract"
        ? field<string>(source.operation, "elementId")
        : source.operation.type === "treeMove" || source.operation.type === "treeRetract"
          ? field<string>(source.operation, "nodeId")
          : undefined;
    if (naming === undefined) continue;
    const seen = closureOf(source.group);
    for (const candidate of operations.values()) {
      const retracts =
        candidate.operation.type === "sequenceRetract" ||
        candidate.operation.type === "treeRetract";
      if (!retracts) continue;
      const target =
        candidate.operation.type === "sequenceRetract"
          ? field<string>(candidate.operation, "elementId")
          : field<string>(candidate.operation, "nodeId");
      if (target !== naming) continue;
      const visible =
        candidate.group.id === source.group.id
          ? candidate.ordinal < source.ordinal
          : seen.has(candidate.group.id);
      if (visible) reject("structuralIdentityNotLive");
    }
  }
}

/**
 * An operation may only target a container that was live where its author stood.
 *
 * Live means active at the author's group start — reachable from a root through publications that
 * had materialized by then — or created earlier in the author's own group. Editing a container
 * whose publication has since lost, or which the author never saw published, would write into
 * state no reader can reach.
 */
function requireLiveTargets(
  scenario: Scenario,
  operations: ReadonlyMap<string, { group: Group; operation: Operation; ordinal: number }>,
  rootKinds: ReadonlyMap<string, string>,
  ownership: ReadonlyMap<string, string>,
): void {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const coverage = deriveCoverage(scenario);
  const cache = new Map<string, ReadonlySet<string>>();
  const liveAtGroupStart = (group: Group): ReadonlySet<string> => {
    const cached = cache.get(group.id);
    if (cached !== undefined) return cached;
    const closure = new Set<string>();
    const pending = [...group.dependencyGroupIds];
    while (pending.length > 0) {
      const id = pending.pop()!;
      if (closure.has(id)) continue;
      closure.add(id);
      pending.push(...(definitions.get(id)?.dependencyGroupIds ?? []));
    }
    const reachable = new Map(
      [...closure].flatMap((id) => {
        const found = definitions.get(id);
        return found === undefined ? [] : [[id, found] as const];
      }),
    );
    const view = visibleOperationsFromGroups(scenario.groups, reachable);
    const live = activeContainers(scenario, view, coverage);
    cache.set(group.id, live);
    return live;
  };

  for (const source of operations.values()) {
    const containerId = (source.operation as Record<string, unknown>)["containerId"];
    if (typeof containerId !== "string" || rootKinds.has(containerId)) continue;
    const live = liveAtGroupStart(source.group);
    if (live.has(containerId)) continue;
    let cursor: string | undefined = containerId;
    const seen = new Set<string>();
    while (cursor !== undefined && !rootKinds.has(cursor) && !live.has(cursor)) {
      if (seen.has(cursor)) break;
      seen.add(cursor);
      const creator = operations.get(cursor);
      if (
        creator?.operation.type !== "containerCreate" ||
        creator.group.id !== source.group.id ||
        creator.ordinal >= source.ordinal
      ) {
        reject("targetNotLive");
      }
      cursor = ownership.get(cursor);
    }
  }
}
