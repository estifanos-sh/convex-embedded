/**
 * The read surface an application sees: what a container holds, and where in it.
 *
 * This sits above the merge engine rather than inside it. The engine answers what a container's
 * value is; an application also needs to know which operation produced it, where an item sits, and
 * whether a container it holds a reference to is still live. Those are not values, so they are
 * derived here — but from the engine's own resolutions, never from a second copy of them. A second
 * copy of cycle-breaking or of placement priority would be a second answer to which write won.
 *
 * Every growing read is a bounded page (`law:crdt-binding-reads`). There is no full-text,
 * full-sequence, or recursive-tree accessor and no `read` namespace: observation uses the entity
 * verbs `get`, `has` and `list` directly on the handle (`law:crdt-binding-observation-verbs`).
 */

import {
  comparePriority,
  locatedOperations,
  visibleOperations,
  type CrdtScalar,
  type Located,
  type Operation,
} from "./merge.js";
import { byBytes, placementWalk, sequenceState, treeState } from "./observe.js";
import { cutPage, requireNumItems, type Page } from "./read.js";
import {
  activeContainers,
  deriveCoverage,
  field,
  maxByPriority,
  referencesAreActive,
  retractedIds,
  scalarKey,
  scoped,
  type Coverage,
  type Scenario,
} from "./state.js";
import { markCoversScalar, textTopology } from "./text.js";

export type Provenance = { readonly operationId: string };

export type RegisterEntry = Provenance & { readonly value: CrdtScalar };
export type MapEntry = Provenance & { readonly key: string; readonly value: CrdtScalar };
export type SequenceEntry = {
  readonly id: string;
  /** The placement that put this element where it is — its own insert, or the move that took it there. */
  readonly positionId: string;
  readonly value: CrdtScalar;
};
export type TextScalarEntry = { readonly id: string; readonly value: string };
export type TextMark = Provenance & { readonly key: string; readonly value: CrdtScalar };
export type TreeEntry = {
  readonly id: string;
  readonly parentNodeId: string | null;
  readonly positionId: string;
  readonly value: CrdtScalar;
};
export type ContainerEntry = {
  readonly id: string;
  readonly kind: string;
  /** `dormant` is a container that exists but lost its ownership race; `undefined` is one nothing created. */
  readonly state?: "active" | "dormant";
};

/**
 * A container's items ordered so a page boundary is reproducible.
 *
 * Ordered containers already have an order. Unordered ones are ordered elsewhere by semantic route;
 * here the corpus's expectations are over the engine's own canonical orderings, so the page is cut
 * from those directly.
 */
const page = <Item>(items: readonly Item[], numItems: number, cursor: number): Page<Item> => {
  const limit = requireNumItems(numItems);
  const rest = items.slice(cursor);
  const cut = cutPage(rest, limit, () => 1);
  return {
    page: cut.page,
    isDone: cursor + cut.page.length >= items.length,
    continueCursor: String(cursor + cut.page.length),
  };
};

export class FieldView {
  private constructor(
    readonly containerId: string,
    private readonly scenario: Scenario,
    private readonly coverage: Coverage,
    /** Everything reachable, hidden included: a hidden item still anchors what came after it. */
    private readonly reached: readonly Located[],
    private readonly visible: readonly Located[],
    private readonly active: ReadonlySet<string>,
  ) {}

  static open(scenario: Scenario, delivery: readonly string[], containerId: string): FieldView {
    const coverage = deriveCoverage(scenario);
    const delivered = visibleOperations(
      { epoch: scenario.epoch, groups: scenario.groups },
      delivery,
    ).located;
    const reached = locatedOperations({ epoch: scenario.epoch, groups: scenario.groups }, delivery);
    const active = activeContainers(scenario, delivered, coverage);
    const visible = delivered.filter((item: Located) =>
      referencesAreActive(item.operation, active),
    );
    return new FieldView(containerId, scenario, coverage, reached, visible, active);
  }

  /**
   * A view is a snapshot, so each derivation over it is computed once and kept.
   *
   * Without this every accessor rebuilds the whole container — the text topology, the tree's
   * cycle-breaking — and a caller doing the obvious thing, listing items and then reading each
   * one, pays for the container once per item. That is not an optimisation detail: a read surface
   * whose cost is quadratic in what it returns cannot be used the way its own pagination invites.
   */
  private readonly memo = new Map<string, unknown>();

  private once<T>(key: string, derive: () => T): T {
    if (!this.memo.has(key)) this.memo.set(key, derive());
    return this.memo.get(key) as T;
  }

  private get own(): readonly Located[] {
    return this.once("own", () => scoped(this.visible, this.containerId));
  }

  /** `register.get` — the winning assignment, or nothing if the register was never written. */
  registerGet(): RegisterEntry | null {
    const winner = maxByPriority(
      this.own.filter((item: Located) => item.operation.type === "registerAssign"),
    );
    return winner === undefined
      ? null
      : { operationId: winner.operation.id, value: field(winner.operation, "value") };
  }

  /** `count.get` — an exact signed sum, so it is a decimal string rather than a float. */
  countGet(): string {
    let total = 0n;
    for (const { operation } of this.own) {
      if (operation.type === "countAdd") total += BigInt(field<string>(operation, "delta"));
    }
    return total.toString();
  }

  private setValues(): CrdtScalar[] {
    return this.once("setValues", () => this.deriveSetValues());
  }

  private deriveSetValues(): CrdtScalar[] {
    const own = this.own;
    const retracted = retractedIds(own, this.coverage);
    const byValue = new Map<string, CrdtScalar>();
    for (const item of own) {
      if (item.operation.type !== "setAdd" || retracted.has(item.operation.id)) continue;
      byValue.set(scalarKey(field(item.operation, "value")), field(item.operation, "value"));
    }
    return [...byValue.entries()].sort(([left], [right]) => byBytes(left, right)).map(([, v]) => v);
  }

  setHas(value: CrdtScalar): boolean {
    const wanted = scalarKey(value);
    return this.setValues().some((held) => scalarKey(held) === wanted);
  }

  setList(numItems: number, cursor = 0): Page<CrdtScalar> {
    return page(this.setValues(), numItems, cursor);
  }

  private mapEntries(): MapEntry[] {
    return this.once("mapEntries", () => this.deriveMapEntries());
  }

  private deriveMapEntries(): MapEntry[] {
    const own = this.own;
    const retracted = retractedIds(own, this.coverage);
    const assigns = own.filter((i) => i.operation.type === "mapAssign");
    const keys = [...new Set(assigns.map((i) => field<string>(i.operation, "key")))].sort(byBytes);
    return keys.flatMap((key) => {
      const winner = maxByPriority(
        assigns.filter(
          (i) => field<string>(i.operation, "key") === key && !retracted.has(i.operation.id),
        ),
      );
      return winner === undefined
        ? []
        : [{ key, operationId: winner.operation.id, value: field(winner.operation, "value") }];
    });
  }

  mapGet(key: string): MapEntry | null {
    return this.mapEntries().find((entry) => entry.key === key) ?? null;
  }

  mapList(numItems: number, cursor = 0): Page<MapEntry> {
    return page(this.mapEntries(), numItems, cursor);
  }

  private sequence(): ReturnType<typeof sequenceState> {
    return this.once("sequence", () => sequenceState(this.own));
  }

  private sequenceEntries(): SequenceEntry[] {
    return this.once("sequenceEntries", () => this.deriveSequenceEntries());
  }

  private deriveSequenceEntries(): SequenceEntry[] {
    const { values, placements, winners, retracted } = this.sequence();
    return placementWalk(placements, winners, retracted)
      .filter((step) => step.visible)
      .map((step) => ({
        id: step.item,
        positionId: winners.get(step.item)!.operation.id,
        value: values.get(step.item)!,
      }));
  }

  sequenceGet(id: string): SequenceEntry | null {
    return this.sequenceEntries().find((entry) => entry.id === id) ?? null;
  }

  sequenceList(numItems: number, cursor = 0): Page<SequenceEntry> {
    return page(this.sequenceEntries(), numItems, cursor);
  }

  /**
   * `position.capture` with left affinity: the anchor is the visible item to the left of the gap.
   *
   * Gap zero has nothing to its left, so it captures absolute start rather than an anchor. That is
   * why the result is nullable: a token at the start of a document does not name an item, and
   * inventing one would make text typed at the start attach to whatever happened to be first.
   */
  sequenceCapture(index: number): string | null {
    const entries = this.sequenceEntries();
    if (index < 0 || index > entries.length) throw new Error(`capture index ${index} out of range`);
    return index === 0 ? null : entries[index - 1]!.positionId;
  }

  /**
   * `position.locate` with left affinity: one past the anchor when it is visible, and the gap it
   * would have occupied when it is not.
   *
   * A losing, retracted, or moved-away placement is walked through rather than skipped, so a token
   * anchored on it still resolves. Otherwise deleting a character would invalidate every cursor
   * that had been sitting after it.
   */
  sequenceLocate(positionId: string | null): number {
    if (positionId === null) return 0;
    const { placements, winners, retracted } = this.sequence();
    let visibleBefore = 0;
    for (const step of placementWalk(placements, winners, retracted)) {
      if (step.placement.operation.id === positionId) return visibleBefore + (step.visible ? 1 : 0);
      if (step.visible) visibleBefore += 1;
    }
    return visibleBefore;
  }

  private textShown(): { readonly id: string; readonly value: string }[] {
    return this.once("textShown", () => this.deriveTextShown());
  }

  private deriveTextShown(): { readonly id: string; readonly value: string }[] {
    const topology = this.topology;
    const retracted = new Set(
      this.own.flatMap(({ operation }) =>
        operation.type === "textRetract" ? field<string[]>(operation, "scalarIds") : [],
      ),
    );
    const contributors = new Set(this.own.map(({ group }) => group.id));
    return topology
      .filter(({ id, contributor }) => contributors.has(contributor) && !retracted.has(id))
      .map(({ id, value }) => ({ id, value }));
  }

  private get reachedOwn(): readonly Located[] {
    return this.once("reachedOwn", () => scoped(this.reached, this.containerId));
  }

  private get topology(): ReturnType<typeof textTopology> {
    return this.once("topology", () => textTopology(this.reachedOwn));
  }

  textGet(scalarId: string): TextScalarEntry | null {
    return this.textShown().find((scalar) => scalar.id === scalarId) ?? null;
  }

  /**
   * `text.list` — bounded in Unicode scalars, carrying the identity of every one it returns.
   *
   * The ids travel with the run because a caller must never derive them from an index into the
   * string: a UTF-16 index is not a scalar index, and the two diverge the moment the text leaves
   * the basic plane.
   */
  textList(numItems: number, cursor = 0): Page<TextScalarEntry> {
    return page(this.textShown(), numItems, cursor);
  }

  textCapture(index: number): string | null {
    const shown = this.textShown();
    if (index < 0 || index > shown.length) throw new Error(`capture index ${index} out of range`);
    return index === 0 ? null : shown[index - 1]!.id;
  }

  textLocate(scalarId: string | null): number {
    if (scalarId === null) return 0;
    const shownIds = new Set(this.textShown().map((scalar) => scalar.id));
    let visibleBefore = 0;
    for (const scalar of textTopology(this.reachedOwn)) {
      if (scalar.id === scalarId) return visibleBefore + (shownIds.has(scalar.id) ? 1 : 0);
      if (shownIds.has(scalar.id)) visibleBefore += 1;
    }
    return visibleBefore;
  }

  private marksOn(scalarId: string): TextMark[] {
    return this.once(`marks:${scalarId}`, () => this.deriveMarksOn(scalarId));
  }

  private deriveMarksOn(scalarId: string): TextMark[] {
    const topology = this.topology;
    const scalar = topology.find((each) => each.id === scalarId);
    if (scalar === undefined) return [];
    const winners = new Map<string, Located>();
    for (const item of this.own) {
      if (item.operation.type !== "textMarkAssign" && item.operation.type !== "textMarkRetract") {
        continue;
      }
      if (!markCoversScalar(this.scenario, item, scalar, topology)) continue;
      const key = field<string>(item.operation, "key");
      const previous = winners.get(key);
      if (previous === undefined || comparePriority(previous.priority, item.priority) < 0) {
        winners.set(key, item);
      }
    }
    return [...winners.entries()]
      .filter(([, item]) => item.operation.type === "textMarkAssign")
      .map(([key, item]) => ({
        key,
        operationId: item.operation.id,
        value: field<CrdtScalar>(item.operation, "value"),
      }))
      .sort((left, right) => byBytes(left.key, right.key));
  }

  textMarkGet(scalarId: string, key: string): TextMark | null {
    return this.marksOn(scalarId).find((mark) => mark.key === key) ?? null;
  }

  /** Marks page separately from text, so a scalar carrying many keys cannot unbound a text page. */
  textMarkList(scalarId: string, numItems: number, cursor = 0): Page<TextMark> {
    return page(this.marksOn(scalarId), numItems, cursor);
  }

  private tree(): ReturnType<typeof treeState> {
    return this.once("tree", () => treeState(this.own));
  }

  private treeChildren(parentNodeId: string | null): TreeEntry[] {
    return this.once(`children:${parentNodeId ?? ""}`, () => this.deriveTreeChildren(parentNodeId));
  }

  private deriveTreeChildren(parentNodeId: string | null): TreeEntry[] {
    const state = this.tree();
    return state
      .orderChildren(parentNodeId)
      .filter((node) => !state.hidden(node))
      .map((node) => ({
        id: node,
        parentNodeId,
        positionId: state.placementOf(node) ?? node,
        value: state.values.get(node)!,
      }));
  }

  treeGet(id: string): TreeEntry | null {
    const state = this.tree();
    if (!state.values.has(id) || state.hidden(id)) return null;
    const parentNodeId = state.parents.get(id) ?? null;
    return this.treeChildren(parentNodeId).find((entry) => entry.id === id) ?? null;
  }

  /** `tree.list` lists exactly one parent's direct children; there is no recursive read. */
  treeList(parentNodeId: string | null, numItems: number, cursor = 0): Page<TreeEntry> {
    return page(this.treeChildren(parentNodeId), numItems, cursor);
  }

  treeCapture(parentNodeId: string | null, index: number): string | null {
    const children = this.treeChildren(parentNodeId);
    if (index < 0 || index > children.length)
      throw new Error(`capture index ${index} out of range`);
    return index === 0 ? null : children[index - 1]!.positionId;
  }

  /**
   * Locate a placement among one parent's children.
   *
   * A placement that lost, or whose parent is hidden, still resolves: it names the gap it would
   * have occupied. Answering "unknown" instead would make a token stop working because someone
   * else moved a node.
   */
  treeLocate(parentNodeId: string | null, positionId: string | null): number {
    if (positionId === null) return 0;
    const visibleChildren = this.treeChildren(parentNodeId);
    const index = visibleChildren.findIndex((entry) => entry.positionId === positionId);
    if (index >= 0) return index + 1;
    // Not a winning placement under this parent: it contributes no visible child, so it names the
    // gap its own anchor reaches. A placement whose node never resolved here — hidden, suppressed,
    // or moved elsewhere — reaches the start.
    return 0;
  }

  /**
   * `container.get` — is this reference still live?
   *
   * Three answers, and they are genuinely three. `active` is the container that won ownership;
   * `dormant` is one that exists but lost, whose content is retained rather than destroyed; and a
   * container nothing ever created has no state at all. Collapsing dormant into unknown would tell
   * an application its data was gone when it is merely unreachable through that path.
   */
  containerGet(id: string): ContainerEntry | null {
    const declared = this.scenario.containers.find((container) => container.id === id);
    const created = this.reached.find(
      (item) => item.operation.type === "containerCreate" && item.operation.id === id,
    );
    const kind =
      declared?.kind ??
      (created === undefined ? undefined : field<string>(created.operation, "kind"));
    if (kind === undefined) return null;
    return { id, kind, state: this.active.has(id) ? "active" : "dormant" };
  }
}

export type { Operation, Scenario };
