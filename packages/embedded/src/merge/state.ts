/**
 * The fold: which operations a set of delivered groups makes visible, in what order, and which
 * containers and retractions are live.
 *
 * Everything here is a pure function of the delivered groups, so two replicas holding the same set
 * agree whatever order they received it in. That is the property the semantic corpus exists to
 * check, and it is why nothing in this module reads a clock, a delivery index, or an arrival order.
 */

import {
  comparePriority,
  mapAssigns,
  maxByPriority,
  ordinal,
  referencesAreActive,
  retractedIds,
  scalarKey,
  scoped,
  type Coverage,
} from "./located.js";
import { Materialized } from "./materialize.js";
import type {
  ContainerKind,
  Group,
  Located,
  Operation,
  OperationOf,
  Priority,
  Scenario,
} from "./model.js";
import { Observe, type Observation } from "./observe.js";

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
      const assigns = mapAssigns(operations);
      const keys = new Set(assigns.map(({ operation }) => operation.key));
      const winners: string[] = [];
      for (const key of keys) {
        const winner = maxByPriority(
          assigns.filter(({ operation }) => operation.key === key && !retracted.has(operation.id)),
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
        located.push({ group, operation, priority: this.priority(group, operation) });
      }
    }
    located.sort((left, right) => comparePriority(left.priority, right.priority));
    return located;
  }

  /** Every authored operation one delivery makes visible. */
  visible(delivery: readonly string[]): Located[] {
    return this.visibleFrom(this.reachable(delivery));
  }

  /**
   * Every authored operation a delivery reaches, hidden ones included.
   *
   * Text needs this: a scalar anchors the one inserted after it, so hiding a group must not delete
   * the anchors its scalars provide — otherwise everything a peer wrote after them would be
   * orphaned and vanish too. Visibility decides what is *shown*, not what holds the sequence
   * together.
   */
  reached(delivery: readonly string[]): Located[] {
    const located: Located[] = [];
    for (const group of this.reachable(delivery).values()) {
      for (const operation of group.operations) {
        if (operation.type === "groupVisibilityAssign") continue;
        located.push({ group, operation, priority: this.priority(group, operation) });
      }
    }
    located.sort((left, right) => comparePriority(left.priority, right.priority));
    return located;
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
    const result = view.visible(groups.map(({ id }) => id));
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
    const ordered = this.scenario.groups
      .flatMap((group) =>
        group.operations
          .filter((operation) => operation.type !== "groupVisibilityAssign")
          .map((operation): Located => ({
            group,
            operation,
            priority: this.priority(group, operation),
          })),
      )
      .sort((left, right) => comparePriority(left.priority, right.priority));

    for (const source of ordered) {
      const retraction = source.operation;
      if (retraction.type !== "setRetract" && retraction.type !== "mapRetract") continue;
      const cut = new Map<string, Group>();
      for (const id of this.dependencies(source.group)) {
        const group = this.#definitions.get(id);
        if (group !== undefined) cut.set(id, group);
      }
      const authored = Number(ordinal(source.operation));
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
      coverage.set(source.operation.id, new Set(covered));
    }
    this.#coverage = coverage;
    return coverage;
  }

  /**
   * The document one delivery materializes to, container by container.
   *
   * Containers are held only while active, so a dynamic container whose publication lost — or was
   * never delivered — contributes nothing rather than appearing detached from any root.
   */
  materialize(delivery: readonly string[]): Materialized {
    const observe = new Observe(this);
    const delivered = this.visible(delivery);
    // Hidden operations included: text reads its topology from this, because a hidden scalar still
    // anchors the ones inserted after it.
    const reached = this.reached(delivery);
    const active = this.active(delivered);

    const kinds = new Map<string, ContainerKind>(
      this.scenario.containers.map((container) => [container.id, container.kind]),
    );
    for (const { operation } of delivered) {
      if (operation.type === "containerCreate" && active.has(operation.id)) {
        kinds.set(operation.id, operation.kind);
      }
    }

    const operations = delivered.filter((item) => referencesAreActive(item.operation, active));
    const table: Record<string, Observation> = {};
    for (const [id, kind] of kinds) {
      if (!active.has(id)) continue;
      const own = scoped(operations, id);
      table[id] =
        kind === "register"
          ? observe.register(own)
          : kind === "count"
            ? observe.count(own)
            : kind === "set"
              ? observe.set(own)
              : kind === "map"
                ? observe.map(own)
                : kind === "sequence"
                  ? observe.sequence(own)
                  : kind === "tree"
                    ? observe.tree(own)
                    : observe.text(scoped(reached, id), own);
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
    const kinds = new Map<string, ContainerKind>(
      this.scenario.containers.map((container) => [container.id, container.kind]),
    );
    const creates = new Map<string, OperationOf<"containerCreate">>();
    for (const { operation } of delivered) {
      if (operation.type === "containerCreate") {
        creates.set(operation.id, operation);
        kinds.set(operation.id, operation.kind);
      }
    }
    const active = new Set(this.scenario.containers.map((container) => container.id));
    let changed = true;
    while (changed) {
      changed = false;
      for (const [containerId, kind] of kinds) {
        if (!active.has(containerId)) continue;
        const owners = materializedOwners(kind, scoped(delivered, containerId), coverage);
        for (const [id, create] of creates) {
          if (active.has(id) || !owners.has(create.owner.operationId)) continue;
          active.add(id);
          changed = true;
        }
      }
    }
    return active;
  }
}
