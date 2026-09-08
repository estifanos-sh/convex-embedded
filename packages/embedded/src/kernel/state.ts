/**
 * Materialization: the state a set of delivered groups adds up to, per container.
 *
 * Split from `merge.ts` because the two answer different questions. That module decides which
 * operations count and in what order; this one decides what each container kind makes of them.
 */

import {
  comparePriority,
  compareBytes,
  heights,
  locatedOperations,
  ordinalOf,
  visibleOperations,
  visibleOperationsFromGroups,
  type Container,
  type ContainerKind,
  type CrdtScalar,
  type Group,
  type Located,
  type Operation,
} from "./merge.js";

const encoder = new TextEncoder();

export type Scenario = {
  readonly epoch: string;
  readonly containers: readonly Container[];
  readonly groups: readonly Group[];
};

const field = <T>(operation: Operation, name: string): T => operation[name] as T;

/** The diagnostic rendering used to compare scalars; equality is by these bytes, not by reference. */
export const scalarKey = (value: CrdtScalar): string => {
  switch (value.type) {
    case "null":
      return "null";
    case "boolean":
    case "string":
      return `${value.type}:${String(value.value)}`;
    case "bigint":
      return `bigint:${value.value}`;
    case "number":
      return `number:${value.bits ?? value.value}`;
    case "bytes":
      return `bytes:${value.base64}`;
    case "container":
      return `container:${value.containerId}`;
    case "array":
      return `array:[${value.items.map(scalarKey).join(",")}]`;
    case "object":
      return `object:{${value.entries.map((e) => `${e.key}=${scalarKey(e.value)}`).join(",")}}`;
  }
};

const maxByPriority = (items: readonly Located[]): Located | undefined =>
  items.reduce<Located | undefined>(
    (best, item) =>
      best === undefined || comparePriority(best.priority, item.priority) < 0 ? item : best,
    undefined,
  );

const scoped = (operations: readonly Located[], containerId: string): Located[] =>
  operations.filter((item) => field<string>(item.operation, "containerId") === containerId);

export type Coverage = ReadonlyMap<string, ReadonlySet<string>>;

/**
 * What each retraction consumes, frozen at the cut its author could see.
 *
 * The cut is the retraction's transitive dependencies plus its own group's earlier operations — not
 * whatever has since been delivered. That is what makes a retraction stable: it consumes the adds
 * its author observed and no others, so revealing a hidden group later cannot retroactively widen
 * it, and hiding one cannot retroactively narrow it.
 */
export const deriveCoverage = (scenario: Scenario): Coverage => {
  const definitions = new Map(scenario.groups.map((group) => [group.id, group]));
  const coverage = new Map<string, ReadonlySet<string>>();
  // Ordered over every authored operation, hidden or not: coverage is a fact about what a
  // retraction's author saw, so a retraction that is currently hidden still has one — and revealing
  // it later must not be the moment its coverage is first decided.
  const heightOf = heights(definitions);
  const ordered = scenario.groups
    .flatMap((group) =>
      group.operations
        .filter((operation) => operation.type !== "groupVisibilityAssign")
        .map((operation) => ({
          group,
          operation,
          priority: [
            heightOf.get(group.id) ?? 0n,
            group.actorId,
            BigInt(group.counter),
            ordinalOf(operation),
          ] as const,
        })),
    )
    .sort((left, right) => comparePriority(left.priority, right.priority)) as Located[];

  for (const source of ordered) {
    const type = source.operation.type;
    if (type !== "setRetract" && type !== "mapRetract") continue;
    const cut = new Map<string, Group>();
    const pending = [...source.group.dependencyGroupIds];
    while (pending.length > 0) {
      const id = pending.pop()!;
      if (cut.has(id)) continue;
      const group = definitions.get(id);
      if (group === undefined) continue;
      cut.set(id, group);
      pending.push(...group.dependencyGroupIds);
    }
    const ordinal = Number(ordinalOf(source.operation));
    if (ordinal > 0) {
      cut.set(source.group.id, {
        ...source.group,
        operations: source.group.operations.slice(0, ordinal),
      });
    }
    const view = visibleOperationsFromGroups(scenario.groups, cut);
    const active = activeContainers(scenario, view, coverage);
    const visible = view.filter((item) => referencesAreActive(item.operation, active));

    // A retraction cannot consume an add another retraction in the same view already consumed.
    const alreadyRetracted = new Set<string>();
    for (const { operation } of visible) {
      if (operation.type === "setRetract" || operation.type === "mapRetract") {
        for (const id of coverage.get(operation.id) ?? []) alreadyRetracted.add(id);
      }
    }
    const covered: string[] = [];
    for (const { operation } of visible) {
      if (alreadyRetracted.has(operation.id)) continue;
      if (
        type === "setRetract" &&
        operation.type === "setAdd" &&
        field<string>(operation, "containerId") ===
          field<string>(source.operation, "containerId") &&
        scalarKey(field<CrdtScalar>(operation, "value")) ===
          scalarKey(field<CrdtScalar>(source.operation, "value"))
      ) {
        covered.push(operation.id);
      }
      if (
        type === "mapRetract" &&
        operation.type === "mapAssign" &&
        field<string>(operation, "containerId") ===
          field<string>(source.operation, "containerId") &&
        field<string>(operation, "key") === field<string>(source.operation, "key")
      ) {
        covered.push(operation.id);
      }
    }
    coverage.set(source.operation.id, new Set(covered));
  }
  return coverage;
};

const valueReferencesAreActive = (value: CrdtScalar, active: ReadonlySet<string>): boolean => {
  if (value.type === "container") return active.has(value.containerId);
  if (value.type === "array") return value.items.every((i) => valueReferencesAreActive(i, active));
  if (value.type === "object") {
    return value.entries.every((e) => valueReferencesAreActive(e.value, active));
  }
  return true;
};

const referencesAreActive = (operation: Operation, active: ReadonlySet<string>): boolean => {
  const containerId = field<string | undefined>(operation, "containerId");
  if (containerId !== undefined && !active.has(containerId)) return false;
  const value = field<CrdtScalar | undefined>(operation, "value");
  return value === undefined ? true : valueReferencesAreActive(value, active);
};

/** The operation ids a container's own state actually publishes, which is what owns a child. */
const materializedOwners = (
  kind: ContainerKind,
  operations: readonly Located[],
  coverage: Coverage,
): ReadonlySet<string> => {
  switch (kind) {
    case "register": {
      const winner = maxByPriority(operations.filter((i) => i.operation.type === "registerAssign"));
      return new Set(winner === undefined ? [] : [winner.operation.id]);
    }
    case "set": {
      const retracted = retractedIds(operations, coverage);
      return new Set(
        operations
          .filter((i) => i.operation.type === "setAdd" && !retracted.has(i.operation.id))
          .map((i) => i.operation.id),
      );
    }
    case "map": {
      const retracted = retractedIds(operations, coverage);
      const assigns = operations.filter((i) => i.operation.type === "mapAssign");
      const keys = new Set(assigns.map((i) => field<string>(i.operation, "key")));
      const winners: string[] = [];
      for (const key of keys) {
        const winner = maxByPriority(
          assigns.filter(
            (i) => field<string>(i.operation, "key") === key && !retracted.has(i.operation.id),
          ),
        );
        if (winner !== undefined) winners.push(winner.operation.id);
      }
      return new Set(winners);
    }
    case "sequence":
      return new Set(
        operations.filter((i) => i.operation.type === "sequenceInsert").map((i) => i.operation.id),
      );
    case "tree":
      return new Set(
        operations.filter((i) => i.operation.type === "treeInsert").map((i) => i.operation.id),
      );
    default:
      return new Set<string>();
  }
};

const retractedIds = (operations: readonly Located[], coverage: Coverage): Set<string> => {
  const retracted = new Set<string>();
  for (const { operation } of operations) {
    if (operation.type === "setRetract" || operation.type === "mapRetract") {
      for (const id of coverage.get(operation.id) ?? []) retracted.add(id);
    }
  }
  return retracted;
};

/**
 * Root containers, plus every dynamic container whose owning publication actually materialized.
 *
 * Grown to a fixpoint because a container published inside another only becomes reachable once its
 * owner is, so one pass would miss a chain.
 */
export const activeContainers = (
  scenario: Scenario,
  delivered: readonly Located[],
  coverage: Coverage,
): ReadonlySet<string> => {
  const kinds = new Map<string, ContainerKind>(
    scenario.containers.map((container) => [container.id, container.kind]),
  );
  const creates = new Map<string, Located>();
  for (const item of delivered) {
    if (item.operation.type === "containerCreate") {
      creates.set(item.operation.id, item);
      kinds.set(item.operation.id, field<ContainerKind>(item.operation, "kind"));
    }
  }
  const active = new Set(scenario.containers.map((container) => container.id));
  let changed = true;
  while (changed) {
    changed = false;
    for (const [containerId, kind] of kinds) {
      if (!active.has(containerId)) continue;
      const owners = materializedOwners(kind, scoped(delivered, containerId), coverage);
      for (const [id, create] of creates) {
        const owner = field<{ operationId: string }>(create.operation, "owner");
        if (active.has(id) || !owners.has(owner.operationId)) continue;
        active.add(id);
        changed = true;
      }
    }
  }
  return active;
};

export { maxByPriority, scoped, field, referencesAreActive, materializedOwners, retractedIds };
export { compareBytes, encoder };

/**
 * The state one delivery produces, per container.
 *
 * Containers are emitted only while active, so a dynamic container whose publication lost — or was
 * never delivered — contributes nothing rather than appearing detached from any root.
 */
export const materialize = async (
  scenario: Scenario,
  delivery: readonly string[],
): Promise<Record<string, unknown>> => {
  const { observeCount, observeMap, observeRegister, observeSequence, observeSet, observeTree } =
    await import("./observe.js");
  const { observeText } = await import("./text.js");

  const coverage = deriveCoverage(scenario);
  const delivered = visibleOperations(
    { epoch: scenario.epoch, groups: scenario.groups },
    delivery,
  ).located;
  // Hidden operations included: text reads its topology from this, because a hidden scalar still
  // anchors the ones inserted after it.
  const reached = locatedOperations({ epoch: scenario.epoch, groups: scenario.groups }, delivery);
  const active = activeContainers(scenario, delivered, coverage);

  const kinds = new Map<string, ContainerKind>(
    scenario.containers.map((container) => [container.id, container.kind]),
  );
  for (const item of delivered) {
    if (item.operation.type !== "containerCreate") continue;
    if (active.has(item.operation.id)) {
      kinds.set(item.operation.id, field<ContainerKind>(item.operation, "kind"));
    }
  }

  const operations = delivered.filter((item) => referencesAreActive(item.operation, active));
  const output: Record<string, unknown> = {};
  for (const [id, kind] of kinds) {
    if (!active.has(id)) continue;
    const own = scoped(operations, id);
    output[id] =
      kind === "register"
        ? observeRegister(own)
        : kind === "count"
          ? observeCount(own)
          : kind === "set"
            ? observeSet(own, coverage)
            : kind === "map"
              ? observeMap(own, coverage)
              : kind === "sequence"
                ? observeSequence(own)
                : kind === "tree"
                  ? observeTree(own)
                  : observeText(scenario, scoped(reached, id), own);
  }
  return output;
};
