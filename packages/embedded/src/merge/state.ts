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

import { Materialized, forest, type TreeNode } from "./materialize.js";
import { comparePriority, compareText } from "./priority.js";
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
import { EmbeddedInvariantError } from "../lib/error";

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

/** `actor:counter:ordinal` by actor, then counter and ordinal as numbers: identity-byte order. */
const byIdentity = (left: string, right: string): number => {
  const [la = "", lc = "0", lo = "0"] = left.split(":");
  const [ra = "", rc = "0", ro = "0"] = right.split(":");
  if (la !== ra) return la < ra ? -1 : 1;
  const counter = BigInt(lc) - BigInt(rc);
  if (counter !== 0n) return counter < 0n ? -1 : 1;
  return Number(lo) - Number(ro);
};

const byBytes = compareText;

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
  if (value === undefined) throw new EmbeddedInvariantError(`no value was inserted for ${id}`);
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
  /** Each group's vector clock over its causal past, `null` where a clock cannot answer exactly. */
  readonly #clocks = new Map<string, ReadonlyMap<string, bigint> | null>();
  readonly #pasts = new Map<string, ReadonlySet<string>>();
  #predecessors: ReadonlyMap<string, bigint> | null | undefined;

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
      if (visiting.has(id)) throw new EmbeddedInvariantError(`dependency cycle at ${id}`);
      const group = groups.get(id);
      if (group === undefined) throw new EmbeddedInvariantError(`unknown group ${id}`);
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
    return this.#located(reachable, this.#visibility(reachable));
  }

  #visibility(reachable: ReadonlyMap<string, Group>): (group: Group) => boolean {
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
    return (group) => {
      const control = group.operations.every((o) => o.type === "groupVisibilityAssign");
      return control || controls.get(group.id)?.visible !== false;
    };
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
   * Whether a group is in `group`'s causal past: its vector clock answers when every group in that
   * past stands on its actor's previous group, as admission's actor chain guarantees; any other
   * history walks the dependencies once per asking group.
   */
  #past(group: Group): (id: string, actor: string, counter: bigint) => boolean {
    const clock = this.#clock(group.id);
    if (clock !== null) return (_, actor, counter) => (clock.get(actor) ?? -1n) >= counter;
    const past = this.#pasts.get(group.id) ?? this.dependencies(group);
    this.#pasts.set(group.id, past);
    return (id) => past.has(id);
  }

  /** Each group's clock, derived from its dependencies' in one pass over the past it has not yet visited. */
  #clock(root: string): ReadonlyMap<string, bigint> | null {
    this.#predecessors ??= State.#predecessorsOf(this.#definitions);
    const predecessors = this.#predecessors;
    if (predecessors === null) return null;
    const pending = [root];
    const opened = new Set<string>();
    for (let id = pending.at(-1); id !== undefined; id = pending.at(-1)) {
      if (this.#clocks.has(id)) {
        pending.pop();
        continue;
      }
      const group = this.#definitions.get(id);
      const waiting = group?.dependencyGroupIds.filter((each) => !this.#clocks.has(each)) ?? [];
      if (group !== undefined && waiting.length > 0 && !opened.has(id)) {
        opened.add(id);
        pending.push(...waiting);
        continue;
      }
      pending.pop();
      // Still waiting after its dependencies were visited: the group sits on a dependency cycle.
      this.#clocks.set(
        id,
        group === undefined || waiting.length > 0 ? null : this.#merged(group, predecessors),
      );
    }
    return this.#clocks.get(root) ?? null;
  }

  /**
   * A group's clock is exact when it names exactly its actor's previous group: every group in its
   * past then holds its own actor's earlier groups, so the past is each actor's prefix.
   */
  #merged(group: Group, predecessors: ReadonlyMap<string, bigint>): Map<string, bigint> | null {
    const clock = new Map<string, bigint>();
    const raise = (actor: string, counter: bigint) => {
      if (counter > (clock.get(actor) ?? -1n)) clock.set(actor, counter);
    };
    for (const id of group.dependencyGroupIds) {
      const past = this.#clocks.get(id);
      const dependency = this.#definitions.get(id);
      if (past === null || past === undefined || dependency === undefined) return null;
      for (const [actor, counter] of past) raise(actor, counter);
      raise(dependency.actorId, BigInt(dependency.counter));
    }
    return clock.get(group.actorId) === predecessors.get(group.id) ? clock : null;
  }

  /** Each group's actor's previous counter; `null` when two groups claim one actor's counter. */
  static #predecessorsOf(groups: ReadonlyMap<string, Group>): ReadonlyMap<string, bigint> | null {
    const byActor = new Map<string, { id: string; counter: bigint }[]>();
    for (const group of groups.values()) {
      const chain = byActor.get(group.actorId) ?? [];
      chain.push({ id: group.id, counter: BigInt(group.counter) });
      byActor.set(group.actorId, chain);
    }
    const predecessors = new Map<string, bigint>();
    for (const chain of byActor.values()) {
      chain.sort((left, right) => (left.counter < right.counter ? -1 : 1));
      for (const [at, { id, counter }] of chain.entries()) {
        const previous = chain[at - 1];
        if (previous === undefined) continue;
        if (previous.counter === counter) return null;
        predecessors.set(id, previous.counter);
      }
    }
    return predecessors;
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
    const retracts = this.scenario.groups.some(({ operations }) =>
      operations.some(({ type }) => type === "setRetract" || type === "mapRetract"),
    );
    if (!retracts) {
      this.#coverage = coverage;
      return coverage;
    }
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
    // Hidden operations included: text reads its topology from this, because a hidden scalar still
    // anchors the ones inserted after it.
    const reached = this.reachedFrom(reachable);
    const visible = this.#visibility(reachable);
    const delivered = reached.filter(({ group }) => visible(group));
    let marking: Marking | undefined;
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
          ? this.#text(
              State.#layout(all.get(id) ?? [], (marking ??= this.#marking(reachable, reached))),
              own,
            )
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
    const reachable = this.reachable(delivery);
    const reached = this.reachedFrom(reachable);
    const visible = this.#visibility(reachable);
    const delivered = reached.filter(({ group }) => visible(group));
    const active = this.active(delivered);
    const live = delivered.filter((item) => referencesAreActive(item.operation, active));
    let marking: Marking | undefined;
    const discarded: Discarded[] = [];
    for (const [containerId, kind] of this.#kinds(delivered)) {
      if (!active.has(containerId)) continue;
      if (kind === "tree") discarded.push(...treeLayout(scoped(live, containerId)).discarded);
      if (kind !== "text") continue;
      const marks = ofType(scoped(live, containerId), "textMarkAssign", "textMarkRetract");
      if (marks.length === 0) continue;
      marking ??= this.#marking(reachable, reached);
      const layout = State.#layout(scoped(reached, containerId), marking);
      for (const mark of marks) {
        if (this.#run(mark, layout).skips) {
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
      case "element":
      case "sequenceRange":
        return kind === "sequence" ? State.ordered(slot, own, own) : undefined;
      case "textRange":
        return kind === "text" ? State.ordered(slot, own, scoped(all, containerId)) : undefined;
    }
  }

  /**
   * The holders of an element or range slot, from one active container's operations alone: `own`
   * those that render, `all` every one delivered, visible or not, which a text's topology keeps.
   */
  static ordered(
    slot: Extract<Slot, { kind: "element" | "sequenceRange" | "textRange" }>,
    own: readonly Located[],
    all: readonly Located[],
  ): readonly string[] | undefined {
    switch (slot.kind) {
      case "element": {
        const { elements, winners } = sequenceOrder(own);
        const winner = winners.get(slot.element);
        return winner !== undefined && elements.some(({ id }) => id === slot.element)
          ? [winner.operation.id]
          : [];
      }
      case "sequenceRange": {
        const { order, shown } = sequenceOrder(own);
        return between(order, shown, slot.from, slot.to);
      }
      case "textRange": {
        const topology = State.topology(all);
        const shown = State.#shown(topology, own);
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

  #marking(reachable: ReadonlyMap<string, Group>, reached: readonly Located[]): Marking {
    const retractions = new Map<string, Located[]>();
    for (const item of ofType(reached, "textRetract")) {
      for (const id of item.operation.scalarIds) {
        const held = retractions.get(id);
        if (held === undefined) retractions.set(id, [item]);
        else held.push(item);
      }
    }
    const controls = new Map<string, Control[]>();
    for (const group of reachable.values()) {
      for (const operation of group.operations) {
        if (operation.type !== "groupVisibilityAssign") continue;
        const control = {
          group,
          priority: this.priority(group, operation),
          visible: operation.visible,
        };
        const held = controls.get(operation.groupId);
        if (held === undefined) controls.set(operation.groupId, [control]);
        else held.push(control);
      }
    }
    return { retractions, controls };
  }

  static #layout(all: readonly Located[], marking: Marking): Layout {
    const topology = State.topology(all);
    return { ...marking, topology, index: new Map(topology.map(({ id }, at) => [id, at])) };
  }

  /**
   * The scalars a reader sees: those of visible groups that no visible retraction names. Hidden
   * and retracted ones stay in the topology because they still anchor what was typed after them.
   */
  static #shown(topology: readonly Scalar[], visible: readonly Located[]): Scalar[] {
    const retracted = new Set(
      ofType(visible, "textRetract").flatMap(({ operation }) => operation.scalarIds),
    );
    const contributors = new Set(visible.map(({ group }) => group.id));
    return topology.filter(
      ({ id, contributor }) => contributors.has(contributor) && !retracted.has(id),
    );
  }

  /**
   * Text: ordered Unicode scalars, and the marks that span them.
   *
   * A mark names the scalars it was authored over, and then extends — or does not — over content
   * inserted later at its boundaries. Which way it extends is the affinity the author chose, and
   * the decision is made against the topology that author could see, never the one that exists
   * now. A mark covers what it names and the span's scalars its author did not know, so its cost
   * is what it covers, never the whole text.
   */
  #text(layout: Layout, visible: readonly Located[]): Observation {
    const { topology, index } = layout;
    const shown = State.#shown(topology, visible);

    const winners = new Map<string, Map<string, TextMark>>();
    for (const mark of ofType(visible, "textMarkAssign", "textMarkRetract")) {
      const run = this.#run(mark, layout);
      if (run.skips) continue;
      const cover = (scalar: Scalar) => {
        const keys = winners.get(scalar.id) ?? new Map<string, TextMark>();
        const previous = keys.get(mark.operation.key);
        if (previous === undefined || comparePriority(previous.priority, mark.priority) < 0) {
          keys.set(mark.operation.key, mark);
        }
        winners.set(scalar.id, keys);
      };
      for (const id of run.named) {
        const at = index.get(id);
        const scalar = at === undefined ? undefined : topology[at];
        if (scalar !== undefined) cover(scalar);
      }
      if (run.first < 0) continue;
      const { start, end } = run.span();
      for (let at = start; at < end; at += 1) {
        const scalar = topology[at];
        if (scalar !== undefined && !run.named.has(scalar.id) && !run.known(scalar)) cover(scalar);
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
   * A mark's run as its author held the text, read off the delivery's topology.
   *
   * The author's cut is its causal past and its own group's earlier operations. Every anchor a cut
   * scalar names is in the cut (admission refuses a noncausal reference), so the cut's topology is
   * the delivery's topology restricted to the cut, and walking the delivery's order while skipping
   * what the author did not hold is walking the author's order. `first` and `last` are the named
   * ends; `skips` is whether the named run skips a scalar the author held without naming it — such
   * a mark is admitted and applies nothing. `span` is where the mark reaches: a named end the
   * author never held bounds nothing, so the mark covers only what it names.
   */
  #run(mark: TextMark, layout: Layout) {
    const { topology, index } = layout;
    const author = mark.group;
    const authored = mark.priority[3];
    const past = this.#past(author);
    const within = (group: string, [, actor, counter, ordinal]: Priority): boolean =>
      group === author.id ? ordinal < authored : past(group, actor, counter);
    const decided = new Map<string, boolean>();
    const showing = (group: Group): boolean => {
      if (group.id === author.id) return true;
      const known = decided.get(group.id);
      if (known !== undefined) return known;
      let winner: Control | undefined;
      for (const control of layout.controls.get(group.id) ?? []) {
        if (!past(control.group.id, control.group.actorId, control.priority[2])) continue;
        if (winner === undefined || comparePriority(winner.priority, control.priority) < 0) {
          winner = control;
        }
      }
      const shown =
        group.operations.every((o) => o.type === "groupVisibilityAssign") ||
        winner?.visible !== false;
      decided.set(group.id, shown);
      return shown;
    };
    const held = (scalar: Scalar | undefined): boolean => {
      if (scalar === undefined || !within(scalar.contributor, scalar.priority)) return false;
      const group = this.#definitions.get(scalar.contributor);
      if (group === undefined || !showing(group)) return false;
      return !(layout.retractions.get(scalar.id) ?? []).some(
        (retraction) =>
          within(retraction.group.id, retraction.priority) && showing(retraction.group),
      );
    };
    // A mark names a set of scalars; the wire spells it in ascending identity order, so its ends
    // are the named scalars earliest and latest in the author's order, never the list's ends.
    const named: ReadonlySet<string> = new Set(mark.operation.scalarIds);
    let first = -1;
    let last = -1;
    for (const id of named) {
      const at = index.get(id);
      const scalar = at === undefined ? undefined : topology[at];
      if (at === undefined || scalar === undefined || !within(scalar.contributor, scalar.priority))
        continue;
      if (first < 0 || at < first) first = at;
      if (at > last) last = at;
    }
    let skips = false;
    for (let at = first; first >= 0 && at <= last && !skips; at += 1) {
      const scalar = topology[at];
      skips = scalar !== undefined && held(scalar) && !named.has(scalar.id);
    }
    const { affinity } = mark.operation;
    const span = (): { readonly start: number; readonly end: number } => {
      let before = first - 1;
      while (before >= 0 && !held(topology[before])) before -= 1;
      let after = last + 1;
      while (after < topology.length && !held(topology[after])) after += 1;
      return {
        start: affinity.start === "fixed" ? first : before < 0 ? 0 : before + 1,
        end: affinity.end === "fixed" ? last + 1 : after,
      };
    };
    const known = (scalar: Scalar): boolean => within(scalar.contributor, scalar.priority);
    return { named, first, last, skips, span, known };
  }
}

/** A visibility control, by the group it names. */
type Control = { readonly group: Group; readonly priority: Priority; readonly visible: boolean };

/**
 * What a delivery's marks read, indexed once: every retraction by the scalar it names, hidden ones
 * included, and every visibility control by the group it names.
 */
type Marking = {
  readonly retractions: ReadonlyMap<string, readonly Located[]>;
  readonly controls: ReadonlyMap<string, readonly Control[]>;
};

/** One text container's scalars in order, and what the runs of its marks read of the delivery. */
type Layout = Marking & {
  readonly topology: readonly Scalar[];
  readonly index: ReadonlyMap<string, number>;
};
