/**
 * The fold: which operations a set of delivered groups makes visible, in what order, which
 * containers and retractions are live, and what each container kind makes of the operations
 * scoped to it.
 *
 * Everything here is a pure function of the delivered groups, so two replicas holding the same set
 * agree whatever order they received it in. That is the property the Hegel parity and convergence
 * laws check, and it is why nothing in this module reads a clock, a delivery index, or an arrival order.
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
  | { readonly kind: "cell"; readonly assigned: false }
  | { readonly kind: "cell"; readonly assigned: true; readonly value: MergeScalar }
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

/**
 * The identities a slot names that must belong to its own container: a node, an element, or the
 * placements and scalars anchoring a range's boundaries. A scalar belongs to its insert.
 */
const anchors = (slot: Slot): string[] => {
  switch (slot.kind) {
    case "node":
      return [slot.node];
    case "element":
      return [slot.element];
    case "sequenceRange":
    case "textRange":
      return [slot.from.anchor, slot.to.anchor].flatMap((anchor) =>
        anchor === "start" || anchor === "end" ? [] : [anchor.split("/")[0] ?? anchor],
      );
    default:
      return [];
  }
};

type Coverage = ReadonlyMap<string, ReadonlySet<string>>;

/**
 * One end of a range: a stable gap beside a placement or scalar, named by its spelling, or the
 * container's `start` or `end`.
 */
export interface SlotBoundary {
  readonly affinity: "left" | "right";
  readonly anchor: string;
}

/** One slot of a container a requirement names. */
export type Slot =
  | { readonly kind: "cell" }
  | { readonly kind: "map"; readonly key: string }
  | { readonly kind: "set"; readonly member: MergeScalar }
  | { readonly kind: "node"; readonly node: string }
  | { readonly kind: "element"; readonly element: string }
  | {
      readonly kind: "sequenceRange" | "textRange";
      readonly from: SlotBoundary;
      readonly to: SlotBoundary;
    };
type TextMark = Located<OperationOf<"textMarkAssign" | "textMarkRetract">>;
type Placement = Located<OperationOf<"sequenceInsert" | "sequenceMove">> & {
  readonly anchor: string | null;
  readonly item: string;
};
/**
 * An operation that holds no place: a tree operation whose node is gone or whose placement the
 * cycle law refused, or a mark whose named run skips a scalar its author held.
 */
export interface Discarded {
  readonly operationId: string;
  readonly reason: "structuralIdentityNotLive" | "treeCycle" | "invalidTextMarkRange";
}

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

/** `actor:counter:ordinal` by actor, then counter and ordinal as numbers: identity-byte order. */
const byIdentity = (left: string, right: string): number => {
  const [la = "", lc = "0", lo = "0"] = left.split(":");
  const [ra = "", rc = "0", ro = "0"] = right.split(":");
  if (la !== ra) return la < ra ? -1 : 1;
  const counter = BigInt(lc) - BigInt(rc);
  if (counter !== 0n) return counter < 0n ? -1 : 1;
  return Number(lo) - Number(ro);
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

/** Every container's operations, in the order `operations` holds them. */
const byContainer = (operations: readonly Located[]): Map<string, Located[]> => {
  const out = new Map<string, Located[]>();
  for (const item of operations) {
    if (!("containerId" in item.operation)) continue;
    const held = out.get(item.operation.containerId);
    if (held === undefined) out.set(item.operation.containerId, [item]);
    else held.push(item);
  }
  return out;
};

/**
 * The rendering scalars are compared by; equality is by these bytes, not by reference. Strings and
 * object keys are JSON-quoted so a delimiter inside one cannot read as structure: the rendering must
 * be injective, or two distinct set members collapse into one.
 */
export const scalarKey = (value: MergeScalar): string => {
  switch (value.type) {
    case "null":
      return "null";
    case "boolean":
      return `boolean:${String(value.value)}`;
    case "string":
      return `string:${JSON.stringify(value.value)}`;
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
      return `object:{${value.entries.map((e) => `${JSON.stringify(e.key)}=${scalarKey(e.value)}`).join(",")}}`;
  }
};

const retractedIds = (operations: readonly Located[], coverage: Coverage): Set<string> => {
  const retracted = new Set<string>();
  for (const { operation } of ofType(operations, "setRetract", "mapRetract")) {
    for (const id of coverage.get(operation.id) ?? []) retracted.add(id);
  }
  return retracted;
};

const cellWinner = (operations: readonly Located[]) =>
  maxByPriority(ofType(operations, "cellAssign"))?.operation;

/** Each key's winning assignment, ascending by key bytes. */
const mapWinners = (operations: readonly Located[], coverage: Coverage) => {
  const retracted = retractedIds(operations, coverage);
  const assigns = ofType(operations, "mapAssign").filter(
    ({ operation }) => !retracted.has(operation.id),
  );
  const keys = [...new Set(assigns.map(({ operation }) => operation.key))].sort(byBytes);
  return keys.flatMap((key) => {
    const winner = maxByPriority(assigns.filter(({ operation }) => operation.key === key));
    return winner === undefined ? [] : [winner.operation];
  });
};

/**
 * The rendered elements in order, and the placement currently positioning each element. An
 * element is rendered only through its winning placement, so a placement that lost, or one whose
 * element is retracted, renders nothing.
 */
const sequenceOrder = (operations: readonly Located[]) => {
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
  const byId = new Map(placements.map((placement) => [placement.operation.id, placement]));
  // Every placement, superseded and retracted ones included, is a stable gap a position can
  // name; only a winning placement of a live element renders.
  const order = walk(
    placements,
    (placement) => placement.anchor,
    (placement) => placement.operation.id,
  );
  const shown = new Set(
    order.filter((id) => {
      const placement = byId.get(id);
      return (
        placement !== undefined &&
        winners.get(placement.item)?.operation.id === id &&
        !retracted.has(placement.item)
      );
    }),
  );
  const elements = order.flatMap((id) => {
    const item = shown.has(id) ? byId.get(id)?.item : undefined;
    return item === undefined ? [] : [{ id: item, value: inserted(values, item) }];
  });
  return { elements, winners, order, shown };
};

/**
 * The members between two boundaries of one ordering, in order; `undefined` when a boundary's
 * anchor is not in the ordering or the range is inverted. `order` holds every gap-bearing member,
 * shown or not, so a boundary beside a retracted or superseded member stays where it was.
 */
const between = (
  order: readonly string[],
  shown: ReadonlySet<string>,
  from: SlotBoundary,
  to: SlotBoundary,
): string[] | undefined => {
  const cut = ({ affinity, anchor }: SlotBoundary): number | undefined => {
    if (anchor === "start") return 0;
    if (anchor === "end") return order.length;
    const at = order.indexOf(anchor);
    if (at < 0) return undefined;
    return affinity === "left" ? at + 1 : at;
  };
  const start = cut(from);
  const end = cut(to);
  if (start === undefined || end === undefined || start > end) return undefined;
  return order.slice(start, end).filter((id) => shown.has(id));
};

/**
 * A tree, with cycles broken by demoting the lowest-priority placement in the cycle.
 *
 * Concurrent moves can each be individually legal and jointly form a cycle, so one has to give
 * way. The one that gives way is the weakest in the cycle, and it falls back to its own next-best
 * placement rather than disappearing — a node never loses its content because two peers
 * disagreed about where it belongs.
 */
const treeLayout = (operations: readonly Located[]) => {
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
  const placements = new Map<string, string | undefined>();
  const pending = [...roots];
  for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
    placements.set(node.id, selected(node.id)?.operation.id);
    pending.push(...node.children);
  }
  // A move of a node that is retracted or was never introduced places nothing; a placement the
  // cycle law refused lost its place, and its node renders at the next candidate instead.
  const discarded: Discarded[] = [];
  for (const [node, bucket] of candidates) {
    if (!values.has(node) || retracted.has(node)) {
      for (const { operation } of bucket) {
        if (operation.type === "treeMove") {
          discarded.push({ operationId: operation.id, reason: "structuralIdentityNotLive" });
        }
      }
      continue;
    }
    for (const { operation } of bucket.slice(0, selectedIndex.get(node) ?? 0)) {
      discarded.push({ operationId: operation.id, reason: "treeCycle" });
    }
  }
  return { roots, placements, discarded };
};

/**
 * Whether the insert that `identity` names was delivered into a container other than
 * `containerId`. An element or node is its insert's identity, so one that belongs to another
 * container can never be present in this one.
 */
const elsewhere = (operations: readonly Located[], identity: string, containerId: string) =>
  operations.some(
    ({ operation }) =>
      operation.id === identity &&
      "containerId" in operation &&
      operation.containerId !== containerId,
  );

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
  // Depth-first on an explicit stack: a text chains every scalar to the one before it, so the
  // order is as deep as the text is long.
  const result: string[] = [];
  const visiting = new Set<string>();
  const frames: Array<{ readonly id: string | null; readonly items: readonly P[]; index: number }> =
    [{ id: null, items: children.get(null) ?? [], index: 0 }];
  for (let top = frames.at(-1); top !== undefined; top = frames.at(-1)) {
    const placement = top.items[top.index];
    if (placement === undefined) {
      frames.pop();
      if (top.id !== null) visiting.delete(top.id);
      continue;
    }
    top.index += 1;
    const id = placement.operation.id;
    if (visiting.has(id)) continue;
    visiting.add(id);
    const item = shown(placement);
    if (item !== undefined) result.push(item);
    frames.push({ id, items: children.get(id) ?? [], index: 0 });
  }
  return result;
};

/** The fold over one scenario's groups. */
export class State {
  readonly scenario: Scenario;
  readonly #definitions: ReadonlyMap<string, Group>;
  readonly #heights: ReadonlyMap<string, bigint>;
  #coverage: Coverage | undefined;

  /** `heights`, when given, are every group's causal height, placed by the clock that held it. */
  constructor(scenario: Scenario, heights?: ReadonlyMap<string, bigint>) {
    this.scenario = scenario;
    this.#definitions = new Map(scenario.groups.map((group) => [group.id, group]));
    this.#heights = heights ?? State.#derive(this.#definitions);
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

  /**
   * The author's cut of the history: every operation its dependencies authored, hidden ones
   * included, plus its own earlier work, each at its own priority; and the groups its view shows.
   *
   * Hidden groups stay in the cut because their scalars still anchor what was inserted after
   * them; they are simply not shown, so the author held none of their scalars.
   */
  authorCut(source: Located): { readonly operations: Located[]; readonly shown: Set<string> } {
    const dependencyIds = this.dependencies(source.group);
    const groups = this.scenario.groups.filter(({ id }) => dependencyIds.has(id));
    const view = new State({ ...this.scenario, groups }, this.#heights);
    const reachable = view.reachable(groups.map(({ id }) => id));
    const operations = view.reachedFrom(reachable);
    const shown = new Set(view.visibleFrom(reachable).map(({ group }) => group.id));
    const authored = ordinal(source.operation);
    for (const operation of source.group.operations) {
      if (ordinal(operation) >= authored || operation.type === "groupVisibilityAssign") continue;
      operations.push({
        group: source.group,
        operation,
        priority: this.priority(source.group, operation),
      });
    }
    shown.add(source.group.id);
    return { operations, shown };
  }

  /**
   * What each retraction consumes, frozen at the cut its author could see.
   *
   * The cut is the retraction's transitive dependencies plus its own group's earlier operations —
   * not whatever has since been delivered — and the retraction covers what the cut holds whether
   * or not it renders there. That is what makes a retraction stable: it consumes the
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
      // Every contribution the author saw, rendered or not: activation follows delivery, so a
      // contribution whose container the author saw dormant is still one it retracted.
      const visible = this.visibleFrom(cut);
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
    const owned = byContainer(operations);
    const all = byContainer(reached);
    for (const [id, kind] of this.#kinds(delivered)) {
      if (!active.has(id)) continue;
      const own = owned.get(id) ?? [];
      table[id] =
        kind === "text"
          ? this.#text(all.get(id) ?? [], own)
          : this.#observe(kind, own, this.coverage).observation;
    }
    return new Materialized(table);
  }

  /**
   * The operations holding one slot in a delivery: the winning assignment of a cell or of one map
   * key, every live add of one set member, or the placement positioning one tree node or sequence
   * element. `undefined` when the container is inactive, the slot does not fit its kind, the slot
   * names a node or element another container holds, or a rendered node has no placement left.
   */
  /**
   * Every tree operation of an active container that holds no place, in identity order: a move
   * of a node retracted or never introduced, and a placement the cycle law refused.
   */
  discarded(delivery: readonly string[]): readonly Discarded[] {
    const delivered = this.visibleFrom(this.reachable(delivery));
    const active = this.active(delivered);
    const live = delivered.filter((item) => referencesAreActive(item.operation, active));
    const discarded: Discarded[] = [];
    for (const [containerId, kind] of this.#kinds(delivered)) {
      if (!active.has(containerId)) continue;
      if (kind === "tree") discarded.push(...treeLayout(scoped(live, containerId)).discarded);
      if (kind !== "text") continue;
      for (const mark of ofType(scoped(live, containerId), "textMarkAssign", "textMarkRetract")) {
        if (this.#run(mark).skips) {
          discarded.push({ operationId: mark.operation.id, reason: "invalidTextMarkRange" });
        }
      }
    }
    return discarded.toSorted((left, right) => byIdentity(left.operationId, right.operationId));
  }

  holders(
    delivery: readonly string[],
    containerId: string,
    slot: Slot,
  ): readonly string[] | undefined {
    const reached = this.reachable(delivery);
    const all = this.reachedFrom(reached);
    if (anchors(slot).some((identity) => elsewhere(all, identity, containerId))) return undefined;
    const delivered = this.visibleFrom(reached);
    const active = this.active(delivered);
    if (!active.has(containerId)) return undefined;
    const kind = this.#kinds(delivered).get(containerId);
    const own = scoped(
      delivered.filter((item) => referencesAreActive(item.operation, active)),
      containerId,
    );
    switch (slot.kind) {
      case "cell": {
        if (kind !== "cell") return undefined;
        const winner = cellWinner(own);
        return winner === undefined ? [] : [winner.id];
      }
      case "map": {
        if (kind !== "map") return undefined;
        const winner = mapWinners(own, this.coverage).find(({ key }) => key === slot.key);
        return winner === undefined ? [] : [winner.id];
      }
      case "set": {
        if (kind !== "set") return undefined;
        const retracted = retractedIds(own, this.coverage);
        const member = scalarKey(slot.member);
        return ofType(own, "setAdd")
          .filter(
            ({ operation }) =>
              !retracted.has(operation.id) && scalarKey(operation.value) === member,
          )
          .map(({ operation }) => operation.id);
      }
      case "node": {
        if (kind !== "tree") return undefined;
        const { placements } = treeLayout(own);
        if (!placements.has(slot.node)) return [];
        const placement = placements.get(slot.node);
        return placement === undefined ? undefined : [placement];
      }
      case "element": {
        if (kind !== "sequence") return undefined;
        const { elements, winners } = sequenceOrder(own);
        const winner = winners.get(slot.element);
        return winner !== undefined && elements.some(({ id }) => id === slot.element)
          ? [winner.operation.id]
          : [];
      }
      case "sequenceRange": {
        if (kind !== "sequence") return undefined;
        const { order, shown } = sequenceOrder(own);
        return between(order, shown, slot.from, slot.to);
      }
      case "textRange": {
        if (kind !== "text") return undefined;
        const { topology, shown } = this.#scalars(scoped(all, containerId), own);
        return between(
          topology.map(({ id }) => id),
          new Set(shown.map(({ id }) => id)),
          slot.from,
          slot.to,
        );
      }
    }
  }

  /**
   * Every visible operation whose container is not active: an edit that landed in a container a
   * concurrent group retired. It stays held and renders nothing.
   */
  dormant(delivery: readonly string[]): readonly string[] {
    const delivered = this.visibleFrom(this.reachable(delivery));
    const active = this.active(delivered);
    return delivered.flatMap(({ operation }) =>
      "containerId" in operation && !active.has(operation.containerId) ? [operation.id] : [],
    );
  }

  /**
   * Root containers, plus every dynamic container whose owning publication actually materialized.
   *
   * Grown to a fixpoint because a container published inside another only becomes reachable once
   * its owner is, so one pass would miss a chain.
   */
  active(delivered: readonly Located[], coverage: Coverage = this.coverage): ReadonlySet<string> {
    const kinds = this.#kinds(delivered);
    const owned = byContainer(delivered);
    const creates = new Map<string, string[]>();
    for (const { operation } of ofType(delivered, "containerCreate")) {
      const owner = operation.owner.operationId;
      creates.set(owner, [...(creates.get(owner) ?? []), operation.id]);
    }
    const active = new Set(this.scenario.containers.map((container) => container.id));
    // A container's owners are a function of its own operations, not of what is active, so the
    // fixpoint is what the roots reach through them.
    const pending = [...active];
    for (let containerId = pending.pop(); containerId !== undefined; containerId = pending.pop()) {
      const kind = kinds.get(containerId);
      if (kind === undefined || kind === "text") continue;
      const { owners } = this.#observe(kind, owned.get(containerId) ?? [], coverage);
      for (const owner of owners) {
        for (const created of creates.get(owner) ?? []) {
          if (active.has(created)) continue;
          active.add(created);
          pending.push(created);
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
      case "cell": {
        const winner = cellWinner(operations);
        return winner === undefined
          ? { observation: { kind, assigned: false }, owners: new Set() }
          : {
              observation: { kind, assigned: true, value: winner.value },
              owners: new Set([winner.id]),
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
        const winners = mapWinners(operations, coverage);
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
    const { elements } = sequenceOrder(operations);
    // A rendered element's value is live, so its insert owns the containers the value names for
    // as long as the element is visible.
    return {
      observation: { kind: "sequence", elements },
      owners: new Set(elements.map(({ id }) => id)),
    };
  }

  #tree(operations: readonly Located[]): Observed {
    const { roots, placements } = treeLayout(operations);
    return { observation: { kind: "tree", roots }, owners: new Set(placements.keys()) };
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
  /**
   * Every scalar in order, hidden and retracted ones included because they still anchor what was
   * typed after them, and the ones a reader sees.
   */
  #scalars(all: readonly Located[], visible: readonly Located[]) {
    const topology = State.topology(all);
    const retracted = new Set(
      ofType(visible, "textRetract").flatMap(({ operation }) => operation.scalarIds),
    );
    const contributors = new Set(visible.map(({ group }) => group.id));
    const shown = topology.filter(
      ({ id, contributor }) => contributors.has(contributor) && !retracted.has(id),
    );
    return { topology, shown };
  }

  #text(all: readonly Located[], visible: readonly Located[]): Observation {
    const { topology, shown } = this.#scalars(all, visible);
    const index = new Map(topology.map(({ id }, at) => [id, at]));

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
  /**
   * A mark's run as its author held the text: the author's order, which of its scalars the author
   * held, where the named ends sit, and whether the named run skips a scalar the author held
   * without naming it — such a mark is admitted and applies nothing.
   */
  #run(mark: TextMark): {
    readonly order: readonly Scalar[];
    readonly held: (at: number) => string | undefined;
    readonly first: number;
    readonly last: number;
    readonly skips: boolean;
  } {
    const cut = this.authorCut(mark);
    const retracted = new Set(
      ofType(
        cut.operations.filter(({ group }) => cut.shown.has(group.id)),
        "textRetract",
      ).flatMap(({ operation }) => operation.scalarIds),
    );
    // A mark belongs to one container: no other container's text bounds it or is skipped by it.
    const order = State.topology(
      ofType(cut.operations, "textInsert").filter(
        ({ operation }) => operation.containerId === mark.operation.containerId,
      ),
    );
    const held = (at: number): string | undefined => {
      const scalar = order[at];
      return scalar === undefined || !cut.shown.has(scalar.contributor) || retracted.has(scalar.id)
        ? undefined
        : scalar.id;
    };
    // A mark names a set of scalars; the wire spells it in ascending identity order, so its ends
    // are the named scalars earliest and latest in the author's order, never the list's ends.
    const named = new Set(mark.operation.scalarIds);
    const first = order.findIndex(({ id }) => named.has(id));
    const last = order.findLastIndex(({ id }) => named.has(id));
    let skips = false;
    if (first >= 0) {
      for (let at = first; at <= last && !skips; at += 1) {
        const id = held(at);
        skips = id !== undefined && !named.has(id);
      }
    }
    return { order, held, first, last, skips };
  }

  #covers(
    mark: TextMark,
    topology: readonly Scalar[],
    index: ReadonlyMap<string, number>,
  ): (scalar: Scalar) => boolean {
    const { scalarIds, affinity } = mark.operation;
    const named = new Set(scalarIds);
    const known = this.dependencies(mark.group);
    let span: { readonly start: number; readonly end: number } | undefined;
    // The span's boundaries are the scalars the author could see on either side of what it named,
    // found by walking out from the named ends through what the author did not hold. A named end
    // the author never held bounds nothing, so the mark covers only what it names.
    const resolved = (): { readonly start: number; readonly end: number } => {
      const { order, held, first, last } = this.#run(mark);
      if (first < 0) return { start: 0, end: 0 };
      let before = first - 1;
      while (before >= 0 && held(before) === undefined) before -= 1;
      let after = last + 1;
      while (after < order.length && held(after) === undefined) after += 1;
      const at = (id: string | undefined): number =>
        id === undefined ? -1 : (index.get(id) ?? -1);
      const beforeId = held(before);
      const afterId = held(after);
      return {
        start:
          affinity.start === "fixed"
            ? at(order[first]?.id)
            : beforeId === undefined
              ? 0
              : at(beforeId) + 1,
        end:
          affinity.end === "fixed"
            ? at(order[last]?.id) + 1
            : afterId === undefined
              ? topology.length
              : at(afterId),
      };
    };
    if (this.#run(mark).skips) return () => false;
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
