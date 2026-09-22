/**
 * The fold: which operations a set of delivered groups makes visible, in what order, which
 * containers and retractions are live, and what each container kind makes of the operations
 * scoped to it.
 *
 * Everything here is a pure function of the delivered groups, so two replicas holding the same set
 * agree whatever order they received it in. That is the property the semantic corpus exists to
 * check, and it is why nothing in this module reads a clock, a delivery index, or an arrival order.
 *
 * Ordered kinds share one rule: a placement's children hang off it by anchor, siblings sort by
 * descending priority, and the walk is depth-first from the absent anchor. That is what makes two
 * replicas agree on order without exchanging indexes.
 */

import { compareBytes } from "./identity.js";
import { Materialized, forest, type TreeNode } from "./materialize.js";
import type {
  ContainerKind,
  Group,
  Located,
  MergeScalar,
  Operation,
  OperationOf,
  Priority,
  Scenario,
} from "./model.js";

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

/** One observation with the operation ids its own state publishes, which is what owns a child. */
type Observed = { readonly observation: Observation; readonly owners: ReadonlySet<string> };

export type Scalar = {
  readonly id: string;
  readonly value: string;
  readonly after: string | null;
  readonly priority: Priority;
  readonly contributor: string;
  readonly operation: string;
};

type Coverage = ReadonlyMap<string, ReadonlySet<string>>;
type TextMark = Located<OperationOf<"textMarkAssign" | "textMarkRetract">>;
type Placement = Located<OperationOf<"sequenceInsert" | "sequenceMove">> & {
  readonly anchor: string | null;
  readonly item: string;
};
type TreePlacement = Located<OperationOf<"treeInsert" | "treeMove">> & {
  readonly node: string;
  readonly parent: string | null;
};

const encoder = new TextEncoder();

export const comparePriority = (left: Priority, right: Priority): number => {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  const actor = compareBytes(encoder.encode(left[1]), encoder.encode(right[1]));
  if (actor !== 0) return actor;
  if (left[2] !== right[2]) return left[2] < right[2] ? -1 : 1;
  return left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0;
};

const byBytes = (left: string, right: string): number =>
  compareBytes(encoder.encode(left), encoder.encode(right));

const descending = <T extends { readonly priority: Priority }>(items: T[]): T[] =>
  items.sort((left, right) => comparePriority(right.priority, left.priority));

const ordinal = (operation: Operation): bigint =>
  BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1));

const maxByPriority = <T extends Located>(items: readonly T[]): T | undefined =>
  items.reduce<T | undefined>(
    (best, item) =>
      best === undefined || comparePriority(best.priority, item.priority) < 0 ? item : best,
    undefined,
  );

const isType = <T extends Operation["type"]>(
  operation: Operation,
  types: readonly T[],
): operation is OperationOf<T> => types.some((type) => type === operation.type);

/** The operations of the named types, narrowed so a caller can read their fields. */
const ofType = <T extends Operation["type"]>(
  operations: readonly Located[],
  ...types: readonly T[]
): Located<OperationOf<T>>[] =>
  operations.flatMap((item) =>
    isType(item.operation, types) ? [{ ...item, operation: item.operation }] : [],
  );

const scoped = (operations: readonly Located[], containerId: string): Located[] =>
  operations.filter(
    ({ operation }) => "containerId" in operation && operation.containerId === containerId,
  );

/** The diagnostic rendering used to compare scalars; equality is by these bytes, not by reference. */
const scalarKey = (value: MergeScalar): string => {
  switch (value.type) {
    case "null":
      return "null";
    case "boolean":
    case "string":
      return `${value.type}:${String(value.value)}`;
    case "integer":
      return `integer:${value.value}`;
    case "float":
      return `float:${value.bits}`;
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

const retractedIds = (operations: readonly Located[], coverage: Coverage): Set<string> => {
  const retracted = new Set<string>();
  for (const { operation } of ofType(operations, "setRetract", "mapRetract")) {
    for (const id of coverage.get(operation.id) ?? []) retracted.add(id);
  }
  return retracted;
};

const valueReferencesAreActive = (value: MergeScalar, active: ReadonlySet<string>): boolean => {
  if (value.type === "container") return active.has(value.containerId);
  if (value.type === "array") return value.items.every((i) => valueReferencesAreActive(i, active));
  if (value.type === "object") {
    return value.entries.every((e) => valueReferencesAreActive(e.value, active));
  }
  return true;
};

/**
 * An ordered insert renders as a placement whatever its value's containers are doing: the element
 * it introduces anchors the elements placed after it, and the value is not read while the element
 * is hidden, which is when its own container is dormant.
 */
const referencesAreActive = (operation: Operation, active: ReadonlySet<string>): boolean => {
  if ("containerId" in operation && !active.has(operation.containerId)) return false;
  if (operation.type === "sequenceInsert" || operation.type === "treeInsert") return true;
  return "value" in operation ? valueReferencesAreActive(operation.value, active) : true;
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
const walk = <
  P extends { readonly priority: Priority; readonly operation: { readonly id: string } },
>(
  placements: readonly P[],
  anchorOf: (placement: P) => string | null,
  shown: (placement: P) => string | undefined,
): string[] => {
  const children = new Map<string | null, P[]>();
  for (const placement of placements) {
    const bucket = children.get(anchorOf(placement)) ?? [];
    bucket.push(placement);
    children.set(anchorOf(placement), bucket);
  }
  for (const bucket of children.values()) descending(bucket);
  const result: string[] = [];
  const visiting = new Set<string>();
  const visit = (anchor: string | null): void => {
    for (const placement of children.get(anchor) ?? []) {
      if (visiting.has(placement.operation.id)) continue;
      visiting.add(placement.operation.id);
      const item = shown(placement);
      if (item !== undefined) result.push(item);
      visit(placement.operation.id);
      visiting.delete(placement.operation.id);
    }
  };
  visit(null);
  return result;
};

/** The fold over one scenario's groups. */
export class State {
  readonly scenario: Scenario;
  readonly #definitions: ReadonlyMap<string, Group>;
  readonly #heights: ReadonlyMap<string, bigint>;
  #coverage: Coverage | undefined;

  constructor(scenario: Scenario) {
    this.scenario = scenario;
    this.#definitions = new Map(scenario.groups.map((group) => [group.id, group]));
    this.#heights = State.#derive(this.#definitions);
  }

  /**
   * A group's causal height is one past the greatest height it depends on.
   *
   * Height leads the priority key, so a group that saw more of the history wins against one that
   * saw less regardless of who authored it. Identity only breaks ties between genuinely concurrent
   * work. Heights come from the whole scenario rather than from any delivered subset, because a
   * group's causal height is a fact about how much history it saw — not about how much of that
   * history the caller happens to be looking at. Deriving it from a subset would let the same
   * group outrank itself depending on the window.
   */
  static #derive(groups: ReadonlyMap<string, Group>): ReadonlyMap<string, bigint> {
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
  }

  /** One insertion contributes one scalar per code point, chained so each anchors the next. */
  static topology(operations: readonly Located[]): Scalar[] {
    const scalars: Scalar[] = [];
    for (const item of ofType(operations, "textInsert")) {
      let after = item.operation.afterScalarId;
      let offset = 0;
      for (const value of item.operation.text) {
        const id = `${item.operation.id}/${offset}`;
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
    const byId = new Map(scalars.map((scalar) => [scalar.id, scalar]));
    return walk(
      scalars.map((scalar) => ({
        priority: scalar.priority,
        operation: scalar,
        anchor: scalar.after,
      })),
      (placement) => placement.anchor,
      (placement) => placement.operation.id,
    ).flatMap((id) => byId.get(id) ?? []);
  }

  get heights(): ReadonlyMap<string, bigint> {
    return this.#heights;
  }

  priority(group: Group, operation: Operation): Priority {
    return [
      this.#heights.get(group.id) ?? 0n,
      group.actorId,
      BigInt(group.counter),
      ordinal(operation),
    ];
  }

  /**
   * The groups a delivery actually admits.
   *
   * A group joins only when it belongs to this epoch and every dependency has already joined, so a
   * group whose cause has not arrived contributes nothing until it does — and one belonging to
   * another epoch contributes nothing ever.
   */
  reachable(delivery: readonly string[]): Map<string, Group> {
    const delivered = new Set(delivery);
    const reachable = new Map<string, Group>();
    let changed = true;
    while (changed) {
      changed = false;
      for (const group of this.scenario.groups) {
        if (reachable.has(group.id)) continue;
        if (!delivered.has(group.id) || group.epoch !== this.scenario.epoch) continue;
        if (!group.dependencyGroupIds.every((id) => reachable.has(id))) continue;
        reachable.set(group.id, group);
        changed = true;
      }
    }
    return reachable;
  }

  /**
   * Every authored (non-control) operation a set of groups makes visible, in priority order.
   *
   * A visibility control is a sole-operation group targeting one of its own actor's groups; the
   * highest-priority control wins, so a hide can be undone by a later reveal and the outcome does
   * not depend on arrival order. A control group is never itself hidden — otherwise a reveal could
   * be silenced by the very hide it was authored to undo.
   */
  visibleFrom(reachable: ReadonlyMap<string, Group>): Located[] {
    const controls = new Map<string, { priority: Priority; visible: boolean }>();
    for (const group of reachable.values()) {
      for (const operation of group.operations) {
        if (operation.type !== "groupVisibilityAssign") continue;
        const candidate = this.priority(group, operation);
        const previous = controls.get(operation.groupId);
        if (previous === undefined || comparePriority(previous.priority, candidate) < 0) {
          controls.set(operation.groupId, { priority: candidate, visible: operation.visible });
        }
      }
    }
    return this.#located(reachable, (group) => {
      const control = group.operations.every((o) => o.type === "groupVisibilityAssign");
      return control || controls.get(group.id)?.visible !== false;
    });
  }

  /**
   * Every authored operation a delivery reaches, hidden ones included.
   *
   * Text needs this: a scalar anchors the one inserted after it, so hiding a group must not delete
   * the anchors its scalars provide — otherwise everything a peer wrote after them would be
   * orphaned and vanish too. Visibility decides what is *shown*, not what holds the sequence
   * together.
   */
  reachedFrom(reachable: ReadonlyMap<string, Group>): Located[] {
    return this.#located(reachable, () => true);
  }

  #located(reachable: ReadonlyMap<string, Group>, shown: (group: Group) => boolean): Located[] {
    const located: Located[] = [];
    for (const group of reachable.values()) {
      if (!shown(group)) continue;
      for (const operation of group.operations) {
        if (operation.type === "groupVisibilityAssign") continue;
        located.push({ group, operation, priority: this.priority(group, operation) });
      }
    }
    return located.sort((left, right) => comparePriority(left.priority, right.priority));
  }

  /** Every group one group transitively depends on. */
  dependencies(group: Group): Set<string> {
    const result = new Set<string>();
    const pending = [...group.dependencyGroupIds];
    for (let id = pending.pop(); id !== undefined; id = pending.pop()) {
      if (result.has(id)) continue;
      result.add(id);
      pending.push(...(this.#definitions.get(id)?.dependencyGroupIds ?? []));
    }
    return result;
  }

  /** Everything the author of one operation could see: its dependencies, plus its own earlier work. */
  authorView(source: Located): Located[] {
    const dependencyIds = this.dependencies(source.group);
    const groups = this.scenario.groups.filter(({ id }) => dependencyIds.has(id));
    const view = new State({ ...this.scenario, groups });
    const result = view.visibleFrom(view.reachable(groups.map(({ id }) => id)));
    const authored = Number(ordinal(source.operation));
    for (const operation of source.group.operations.slice(0, authored)) {
      if (operation.type === "groupVisibilityAssign") continue;
      result.push({ group: source.group, operation, priority: source.priority });
    }
    return result;
  }

  /**
   * What each retraction consumes, frozen at the cut its author could see.
   *
   * The cut is the retraction's transitive dependencies plus its own group's earlier operations —
   * not whatever has since been delivered. That is what makes a retraction stable: it consumes the
   * adds its author observed and no others, so revealing a hidden group later cannot retroactively
   * widen it, and hiding one cannot retroactively narrow it.
   */
  get coverage(): Coverage {
    if (this.#coverage !== undefined) return this.#coverage;
    const coverage = new Map<string, ReadonlySet<string>>();
    // Ordered over every authored operation, hidden or not: coverage is a fact about what a
    // retraction's author saw, so a retraction that is currently hidden still has one — and
    // revealing it later must not be the moment its coverage is first decided.
    const ordered = this.reachedFrom(this.#definitions);
    for (const source of ofType(ordered, "setRetract", "mapRetract")) {
      const retraction = source.operation;
      const cut = new Map<string, Group>();
      for (const id of this.dependencies(source.group)) {
        const group = this.#definitions.get(id);
        if (group !== undefined) cut.set(id, group);
      }
      const authored = Number(ordinal(retraction));
      if (authored > 0) {
        cut.set(source.group.id, {
          ...source.group,
          operations: source.group.operations.slice(0, authored),
        });
      }
      const view = this.visibleFrom(cut);
      const active = this.active(view, coverage);
      const visible = view.filter((item) => referencesAreActive(item.operation, active));
      // A retraction cannot consume an add another retraction in the same view already consumed.
      const alreadyRetracted = retractedIds(visible, coverage);
      const covered: string[] = [];
      for (const { operation } of visible) {
        if (alreadyRetracted.has(operation.id)) continue;
        if (
          retraction.type === "setRetract" &&
          operation.type === "setAdd" &&
          operation.containerId === retraction.containerId &&
          scalarKey(operation.value) === scalarKey(retraction.value)
        ) {
          covered.push(operation.id);
        }
        if (
          retraction.type === "mapRetract" &&
          operation.type === "mapAssign" &&
          operation.containerId === retraction.containerId &&
          operation.key === retraction.key
        ) {
          covered.push(operation.id);
        }
      }
      coverage.set(retraction.id, new Set(covered));
    }
    this.#coverage = coverage;
    return coverage;
  }

  /** The kinds of every container a delivery can hold: the roots and every create it delivered. */
  #kinds(delivered: readonly Located[]): Map<string, ContainerKind> {
    const kinds = new Map(
      this.scenario.containers.map((container) => [container.id, container.kind]),
    );
    for (const { operation } of ofType(delivered, "containerCreate")) {
      kinds.set(operation.id, operation.kind);
    }
    return kinds;
  }

  /**
   * The document one delivery materializes to, container by container.
   *
   * Containers are held only while active, so a dynamic container whose publication lost — or was
   * never delivered — contributes nothing rather than appearing detached from any root.
   */
  materialize(delivery: readonly string[]): Materialized {
    const reachable = this.reachable(delivery);
    const delivered = this.visibleFrom(reachable);
    // Hidden operations included: text reads its topology from this, because a hidden scalar still
    // anchors the ones inserted after it.
    const reached = this.reachedFrom(reachable);
    const active = this.active(delivered);
    const operations = delivered.filter((item) => referencesAreActive(item.operation, active));
    const table: Record<string, Observation> = {};
    for (const [id, kind] of this.#kinds(delivered)) {
      if (!active.has(id)) continue;
      const own = scoped(operations, id);
      table[id] =
        kind === "text"
          ? this.#text(scoped(reached, id), own)
          : this.#observe(kind, own, this.coverage).observation;
    }
    return new Materialized(table);
  }

  /**
   * Root containers, plus every dynamic container whose owning publication actually materialized.
   *
   * Grown to a fixpoint because a container published inside another only becomes reachable once
   * its owner is, so one pass would miss a chain.
   */
  active(delivered: readonly Located[], coverage: Coverage = this.coverage): ReadonlySet<string> {
    const kinds = this.#kinds(delivered);
    const creates = ofType(delivered, "containerCreate").map(({ operation }) => operation);
    const active = new Set(this.scenario.containers.map((container) => container.id));
    let changed = true;
    while (changed) {
      changed = false;
      for (const [containerId, kind] of kinds) {
        if (!active.has(containerId) || kind === "text") continue;
        const { owners } = this.#observe(kind, scoped(delivered, containerId), coverage);
        for (const create of creates) {
          if (active.has(create.id) || !owners.has(create.owner.operationId)) continue;
          active.add(create.id);
          changed = true;
        }
      }
    }
    return active;
  }

  #observe(
    kind: Exclude<ContainerKind, "text">,
    operations: readonly Located[],
    coverage: Coverage,
  ): Observed {
    switch (kind) {
      case "register": {
        const winner = maxByPriority(ofType(operations, "registerAssign"));
        return winner === undefined
          ? { observation: { kind, assigned: false }, owners: new Set() }
          : {
              observation: { kind, assigned: true, value: winner.operation.value },
              owners: new Set([winner.operation.id]),
            };
      }
      case "count": {
        let value = 0n;
        for (const { operation } of ofType(operations, "countAdd"))
          value += BigInt(operation.delta);
        // Exact: a count is a sum of signed integers, never a float, so it has no rounding to
        // disagree on.
        return { observation: { kind, value: value.toString() }, owners: new Set() };
      }
      case "set": {
        const retracted = retractedIds(operations, coverage);
        const adds = ofType(operations, "setAdd").filter(
          ({ operation }) => !retracted.has(operation.id),
        );
        const byValue = new Map(
          adds.map(({ operation }) => [scalarKey(operation.value), operation.value]),
        );
        return {
          observation: {
            kind,
            values: [...byValue.entries()]
              .sort(([l], [r]) => byBytes(l, r))
              .map(([, value]) => value),
          },
          owners: new Set(adds.map(({ operation }) => operation.id)),
        };
      }
      case "map": {
        const retracted = retractedIds(operations, coverage);
        const assigns = ofType(operations, "mapAssign").filter(
          ({ operation }) => !retracted.has(operation.id),
        );
        const keys = [...new Set(assigns.map(({ operation }) => operation.key))].sort(byBytes);
        const winners = keys.flatMap((key) => {
          const winner = maxByPriority(assigns.filter(({ operation }) => operation.key === key));
          return winner === undefined ? [] : [winner.operation];
        });
        return {
          observation: { kind, entries: winners.map(({ key, value }) => ({ key, value })) },
          owners: new Set(winners.map(({ id }) => id)),
        };
      }
      case "sequence":
        return this.#sequence(operations);
      case "tree":
        return this.#tree(operations);
    }
  }

  #sequence(operations: readonly Located[]): Observed {
    const values = new Map(
      ofType(operations, "sequenceInsert").map(({ operation }) => [
        operation.elementId,
        operation.value,
      ]),
    );
    const placements: Placement[] = ofType(operations, "sequenceInsert", "sequenceMove").map(
      (item) => ({
        ...item,
        anchor: item.operation.afterPositionId,
        item: item.operation.elementId,
      }),
    );
    const retracted = new Set(
      ofType(operations, "sequenceRetract").map(({ operation }) => operation.elementId),
    );
    const winners = new Map<string, Placement>();
    for (const placement of placements) {
      if (!values.has(placement.item)) continue;
      const previous = winners.get(placement.item);
      if (previous === undefined || comparePriority(previous.priority, placement.priority) < 0) {
        winners.set(placement.item, placement);
      }
    }
    const elements = walk(
      placements,
      (placement) => placement.anchor,
      (placement) =>
        winners.get(placement.item)?.operation.id === placement.operation.id &&
        !retracted.has(placement.item)
          ? placement.item
          : undefined,
    ).map((id) => ({ id, value: inserted(values, id) }));
    // A rendered element's value is live, so its insert owns the containers the value names for
    // as long as the element is visible.
    return {
      observation: { kind: "sequence", elements },
      owners: new Set(elements.map(({ id }) => id)),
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
  #tree(operations: readonly Located[]): Observed {
    const values = new Map(
      ofType(operations, "treeInsert").map(({ operation }) => [operation.nodeId, operation.value]),
    );
    const candidates = new Map<string, TreePlacement[]>();
    for (const item of ofType(operations, "treeInsert", "treeMove")) {
      const { operation } = item;
      const bucket = candidates.get(operation.nodeId) ?? [];
      bucket.push({ ...item, node: operation.nodeId, parent: operation.parentNodeId });
      candidates.set(operation.nodeId, bucket);
    }
    for (const bucket of candidates.values()) descending(bucket);
    const retracted = new Set(
      ofType(operations, "treeRetract").map(({ operation }) => operation.nodeId),
    );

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
      const under = [...candidates.values()]
        .flat()
        .filter((placement) => placement.parent === parent);
      const ordered = walk(
        under,
        (placement) => placement.operation.afterPositionId,
        (placement) =>
          selected(placement.node)?.operation.id === placement.operation.id &&
          parents.get(placement.node) === parent
            ? placement.node
            : undefined,
      );
      if (parent === null) {
        // A node whose every placement lost cycle-breaking has no parent left to hang from, so it
        // stands at the root rather than vanishing with the placement that lost.
        ordered.push(
          ...[...values.keys()].filter((node) => selected(node) === undefined).sort(byBytes),
        );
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

    const roots = forest(
      children(null).filter((node) => !hidden(node)),
      (node) => node,
      (node) => children(node).filter((child) => !hidden(child)),
      (node) => inserted(values, node),
    );
    const owners = new Set<string>();
    const pending = [...roots];
    for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
      owners.add(node.id);
      pending.push(...node.children);
    }
    return { observation: { kind: "tree", roots }, owners };
  }

  /**
   * Text: ordered Unicode scalars, and the marks that span them. `all` holds the hidden operations
   * too: a hidden scalar still anchors the ones after it.
   *
   * A mark names the scalars it was authored over, and then extends — or does not — over content
   * inserted later at its boundaries. Which way it extends is the affinity the author chose, and
   * the decision is made against the topology that author could see, never the one that exists
   * now.
   */
  #text(all: readonly Located[], visible: readonly Located[]): Observation {
    const topology = State.topology(all);
    const index = new Map(topology.map(({ id }, at) => [id, at]));
    const retracted = new Set(
      ofType(visible, "textRetract").flatMap(({ operation }) => operation.scalarIds),
    );
    const contributors = new Set(visible.map(({ group }) => group.id));
    const shown = topology.filter(
      ({ id, contributor }) => contributors.has(contributor) && !retracted.has(id),
    );

    const winners = new Map<string, Map<string, TextMark>>();
    for (const mark of ofType(visible, "textMarkAssign", "textMarkRetract")) {
      const covers = this.#covers(mark, topology, index);
      for (const scalar of topology) {
        if (!covers(scalar)) continue;
        const keys = winners.get(scalar.id) ?? new Map<string, TextMark>();
        const previous = keys.get(mark.operation.key);
        if (previous === undefined || comparePriority(previous.priority, mark.priority) < 0) {
          keys.set(mark.operation.key, mark);
        }
        winners.set(scalar.id, keys);
      }
    }

    const shownAt = new Map(shown.map(({ id }, at) => [id, at]));
    const marks = [...winners.entries()]
      .flatMap(([scalar, keys]) =>
        [...keys.entries()].flatMap(([key, { operation }]): Mark[] =>
          operation.type === "textMarkAssign"
            ? [{ item: scalar, key, value: operation.value }]
            : [],
        ),
      )
      .filter(({ item }) => shownAt.has(item))
      .sort(
        (left, right) =>
          (shownAt.get(left.item) ?? 0) - (shownAt.get(right.item) ?? 0) ||
          byBytes(left.key, right.key),
      );

    return {
      kind: "text",
      text: shown.map(({ value }) => value).join(""),
      scalars: shown.map(({ id }) => id),
      marks,
    };
  }

  /**
   * Whether one mark covers a scalar, decided once per mark against its author's own view.
   *
   * A scalar the mark explicitly named is always covered. Beyond that a scalar is covered only if
   * it was *unknown* to the author — content that arrived after the fact — and falls inside the
   * span the author's own anchors describe. A scalar the author could already see and chose not to
   * name is never swept in later.
   */
  #covers(
    mark: TextMark,
    topology: readonly Scalar[],
    index: ReadonlyMap<string, number>,
  ): (scalar: Scalar) => boolean {
    const { scalarIds, affinity } = mark.operation;
    const named = new Set(scalarIds);
    const known = this.dependencies(mark.group);
    let span: { readonly start: number; readonly end: number } | undefined;
    const resolved = (): { readonly start: number; readonly end: number } => {
      const authorOperations = this.authorView(mark);
      const authorRetracted = new Set(
        ofType(authorOperations, "textRetract").flatMap(({ operation }) => operation.scalarIds),
      );
      const authorVisible = State.topology(authorOperations).filter(
        ({ id }) => !authorRetracted.has(id),
      );
      const first = authorVisible.findIndex(({ id }) => id === scalarIds[0]);
      const last = authorVisible.findIndex(({ id }) => id === scalarIds.at(-1));
      const firstScalar = authorVisible[first];
      const lastScalar = authorVisible[last];
      if (firstScalar === undefined || lastScalar === undefined || last < first) {
        throw new Error(`invalid text mark range ${mark.operation.id}`);
      }
      const at = (id: string): number => index.get(id) ?? -1;
      const before = authorVisible[first - 1]?.id;
      const after = authorVisible[last + 1]?.id;
      return {
        start:
          affinity.start === "fixed"
            ? at(firstScalar.id)
            : before === undefined
              ? 0
              : at(before) + 1,
        end:
          affinity.end === "fixed"
            ? at(lastScalar.id) + 1
            : after === undefined
              ? topology.length
              : at(after),
      };
    };
    return (scalar) => {
      if (named.has(scalar.id)) return true;
      if (
        known.has(scalar.contributor) ||
        (scalar.contributor === mark.group.id &&
          BigInt(scalar.operation.slice(scalar.operation.lastIndexOf(":") + 1)) <
            ordinal(mark.operation))
      )
        return false;
      span ??= resolved();
      const here = index.get(scalar.id) ?? -1;
      return here >= span.start && here < span.end;
    };
  }
}
