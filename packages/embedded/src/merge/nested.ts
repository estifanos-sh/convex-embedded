import { EmbeddedInvalidArgumentError } from "../lib/error";
import { record } from "../lib/record";
import type { Shape } from "./shape";
import type {
  ContainerRef,
  ElementId,
  FieldValue,
  Identity,
  NodeId,
  OperationId,
  ScalarRun,
  ScalarSelector,
} from "./binding";
import { Diff, scalarLength } from "./diff";
import { mergeValue, valueKey } from "./value.js";
import { Patch } from "./patch";
import type { Editor, PlacementAnchor, Target } from "./editor";
import type { ContainerKind } from "./operation";

type Ref<K extends ContainerKind = ContainerKind> = ContainerRef<unknown, K>;
type MapShape = Extract<Shape, { kind: "map" }>;

/** One element of a list as the base holds it: its identity, placement, and item map. */
export interface BaseElement {
  readonly element: ElementId<unknown>;
  readonly position: Identity<unknown, "position:sequence">;
  readonly item: Ref<"map"> | undefined;
}

/** One node of a tree as the base holds it: its identity, parent, placement and item map. */
export interface BaseNode {
  readonly node: NodeId<unknown>;
  readonly parent: string | null;
  readonly position: Identity<unknown, "position:tree">;
  readonly item: Ref<"map"> | undefined;
}

/**
 * The structure of the field as the mutation found it, where a document's diff needs identities
 * its rendered value does not carry: the container behind each key and the placement of each list
 * element. The device answers it from its own reads, the deployment from the carried group's cut,
 * and both hand the diff the same identities, so both compile the same group.
 */
export interface Base {
  /** Each key of a map holding a container, and that container. */
  containers(target: Ref<"map"> | null): Promise<ReadonlyMap<string, Ref>>;
  /** Each element of a list, by the `_id` its item renders. */
  elements(target: Ref<"sequence">): Promise<ReadonlyMap<string, BaseElement>>;
  /** Each node of a tree, by the `_id` it renders, in render order, parents before children. */
  nodes(target: Ref<"tree">): Promise<ReadonlyMap<string, BaseNode>>;
  /** The scalars a text renders at each of `indexes`, read together; an index past the text has none. */
  locate(
    target: Ref<"text"> | null,
    indexes: readonly number[],
  ): Promise<ReadonlyMap<number, ScalarSelector<unknown>>>;
  /**
   * The mark keys a scalar inserted at each of `indexes` renders before any mark names it: per
   * key, the highest window covering the scalar before the insertion and ending past it, when it
   * assigns. An insertion at the start has none.
   */
  carried(
    target: Ref<"text"> | null,
    indexes: readonly number[],
  ): Promise<ReadonlyMap<number, ReadonlySet<string>>>;
}

const EMPTY: Readonly<Record<string, ContainerKind | undefined>> = {
  text: "text",
  count: "count",
  set: "set",
  cell: "cell",
  map: "map",
  list: "sequence",
  tree: "tree",
};

/**
 * A write of a document compiled into its editor's verbs, key by key as its shape declares: a
 * plain value is assigned whole, a nested kind is diffed by that kind's law into its container,
 * and a container the base does not hold yet is created and filled in the same group. The order
 * of the verbs is a function of the base and the value alone, so both engines compile one group.
 */
export class Nested {
  constructor(
    private readonly editor: Editor,
    private readonly base: Base,
  ) {}

  write(shape: MapShape, before: unknown, after: unknown): Promise<void> {
    return this.#map(null, shape, object(before), object(after), false);
  }

  /** A rich text field's write: its root text's characters, then its marks. */
  text(before: unknown, after: unknown): Promise<void> {
    return this.#text(null, before, after, true);
  }

  async #map(
    target: Ref<"map"> | null,
    shape: MapShape,
    before: Record<string, unknown>,
    after: Record<string, unknown>,
    fresh: boolean,
  ): Promise<void> {
    const { editor } = this;
    const at: Target<"map"> = target ?? editor.root;
    // Read only once a key the shape types as a container needs it: a map of plain values never
    // reads its base.
    let containers: ReadonlyMap<string, Ref> | undefined = fresh ? new Map() : undefined;
    const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])].sort();
    for (const key of keys) {
      if (key === "_id" && target !== null) continue;
      const nested: Shape = shape.keys[key] ?? { kind: "value" };
      const had = Object.hasOwn(before, key) && before[key] !== undefined;
      const value = after[key];
      if (!Object.hasOwn(after, key) || value === undefined) {
        if (had) await editor.map.retract({ target: at, key });
        continue;
      }
      if (nested.kind === "value") {
        if (!had || convexKey(before[key]) !== convexKey(value))
          await editor.map.assign({ target: at, key, value: plain(value) });
        continue;
      }
      containers ??= await this.base.containers(target);
      const held = containers.get(key);
      if (held !== undefined && held.kind === EMPTY[nested.kind]) {
        await this.#container(held, nested, before[key], value, false);
        continue;
      }
      await editor.map.assign({ target: at, key, value: await this.#create(nested, value) });
    }
  }

  /** A new container of `shape`'s kind, filled with `value` in this group. */
  async #create(shape: Exclude<Shape, { kind: "value" }>, value: unknown): Promise<Ref> {
    const { editor } = this;
    const created: Ref =
      shape.kind === "text"
        ? await editor.text()
        : shape.kind === "count"
          ? await editor.count()
          : shape.kind === "set"
            ? await editor.set()
            : shape.kind === "cell"
              ? await editor.cell()
              : shape.kind === "map"
                ? await editor.map()
                : shape.kind === "tree"
                  ? await editor.tree()
                  : await editor.sequence();
    await this.#container(created, shape, empty(shape), value, true);
    return created;
  }

  async #container(
    ref: Ref,
    shape: Exclude<Shape, { kind: "value" }>,
    before: unknown,
    after: unknown,
    fresh: boolean,
  ): Promise<void> {
    const { editor } = this;
    switch (shape.kind) {
      case "text":
        return await this.#text(narrow(ref, "text"), before, after, shape.marks === true);
      case "count":
        for (const change of new Diff("count", before, after).changes)
          if (change.type === "delta")
            await editor.count.add({ target: narrow(ref, "count"), delta: change.delta });
        return;
      case "set":
        for (const change of new Diff("set", before, after).changes)
          if (change.type === "member") {
            const value = plain(change.value);
            const target = narrow(ref, "set");
            await (change.add
              ? editor.set.add({ target, value })
              : editor.set.retract({ target, value }));
          }
        return;
      case "cell":
        if (fresh || convexKey(before) !== convexKey(after))
          await editor.cell.assign({ target: narrow(ref, "cell"), value: plain(after ?? null) });
        return;
      case "map":
        return await this.#map(narrow(ref, "map"), shape, object(before), object(after), fresh);
      case "list":
        return shape.item.kind === "value"
          ? await this.#values(narrow(ref, "sequence"), before, after, fresh)
          : await this.#list(narrow(ref, "sequence"), shape.item, before, after, fresh);
      case "tree":
        return await this.#tree(narrow(ref, "tree"), shape.item, before, after, fresh);
    }
  }

  /**
   * A text's characters by the text law, then, for a rich text, each mark whose value on a
   * character changed: assigned where the written marks hold a value the base's did not, and
   * retracted where they hold none, over the runs of characters that changed alike. An inserted
   * character is assigned every mark it is written with, and retracted every key a window over
   * its place would render on it but it is written without, so it reads back as written.
   */
  async #text(
    ref: Ref<"text"> | null,
    before: unknown,
    after: unknown,
    marked: boolean,
  ): Promise<void> {
    const { editor } = this;
    const target: Target<"text"> = ref ?? editor.root;
    const base = marked ? rich(before) : { text: before, marks: [] };
    const written = marked ? rich(after) : { text: after, marks: [] };
    // Where each run of written characters came from: base characters, or ones this write
    // inserted. Only a rich text's marks read it.
    const pieces: Piece[] = [];
    let kept = 0;
    let at = 0;
    const keep = (until: number) => {
      if (until <= kept) return;
      pieces.push({ at, base: kept, length: until - kept });
      at += until - kept;
    };
    const diff = new Diff("text", base.text, written.text);
    const located = await this.base.locate(ref, Patch.indexes(diff));
    for (const change of diff.changes) {
      if (change.type !== "splice") continue;
      if (marked) keep(change.index);
      if (change.remove > 0) {
        const scalars: ScalarRun<unknown>[] = [];
        for (let index = change.index; index < change.index + change.remove; index += 1)
          runOf(scalars, scalarAt(located, index));
        await editor.text.retract({ target, scalars });
      }
      kept = change.index + change.remove;
      if (change.insert === "") continue;
      const previous = change.index === 0 ? null : scalarAt(located, change.index - 1);
      const inserted = await editor.text.insert({
        target,
        at: previous === null ? { type: "start" } : { type: "after", anchor: previous },
        text: change.insert,
      });
      if (!marked) continue;
      const length = scalarLength(change.insert);
      pieces.push({ at, length, operationId: inserted.id, anchor: change.index });
      at += length;
    }
    if (!marked) return;
    keep(scalarLength(String(base.text)));
    const had = spans(base.marks);
    const has = spans(written.marks);
    const valued = new Map(written.marks.map(({ value }) => [convexKey(value), value]));
    const insertions = [
      ...new Set(
        pieces.flatMap((piece) => ("anchor" in piece && piece.anchor > 0 ? [piece.anchor] : [])),
      ),
    ];
    const carried = await this.base.carried(ref, insertions);
    const keys = [
      ...new Set([
        ...had.keys(),
        ...has.keys(),
        ...[...carried.values()].flatMap((held) => [...held]),
      ]),
    ].sort();
    // Per key, the runs of characters whose mark the write changes. A run is cut only where a
    // piece or a span of that key starts or ends, so the work is the marks and the characters
    // that change, never the characters times the keys.
    const changes = new Map<string, Change[]>();
    for (const key of keys) {
      const after = has.get(key) ?? [];
      const before = had.get(key) ?? [];
      const found: Change[] = [];
      for (const piece of pieces) {
        const end = piece.at + piece.length;
        if ("base" in piece) {
          for (const cut of cuts(piece.at, end, after, before, piece.at - piece.base))
            if (cut.wanted !== cut.had) found.push({ ...cut, piece });
          continue;
        }
        const carries = carried.get(piece.anchor)?.has(key) === true;
        for (const cut of cuts(piece.at, end, after, [], 0))
          if (cut.wanted !== undefined || carries) found.push({ ...cut, piece });
      }
      changes.set(key, found);
    }
    // Every base scalar whose marks change is located in one read, before any is marked.
    const changed = new Set<number>();
    for (const found of changes.values())
      for (const { from, to, piece } of found)
        if ("base" in piece)
          for (let index = from; index < to; index += 1) changed.add(piece.base + index - piece.at);
    const marking = await this.base.locate(ref, [...changed]);
    const affinity = { start: "fixed", end: "fixed" } as const;
    for (const [key, found] of changes) {
      let open: { value: string | undefined; scalars: ScalarRun<unknown>[] } | undefined;
      const flush = async () => {
        if (open === undefined) return;
        const { value, scalars } = open;
        open = undefined;
        if (value === undefined) await editor.text.mark.retract({ target, scalars, key, affinity });
        else
          await editor.text.mark.assign({
            target,
            scalars,
            key,
            value: plain(valued.get(value) ?? null),
            affinity,
          });
      };
      let reached = -1;
      for (const { from, to, wanted, piece } of found) {
        if (from !== reached || (open !== undefined && open.value !== wanted)) await flush();
        open ??= { value: wanted, scalars: [] };
        for (let index = from; index < to; index += 1)
          runOf(
            open.scalars,
            "base" in piece
              ? scalarAt(marking, piece.base + index - piece.at)
              : { operationId: piece.operationId, scalarOffset: index - piece.at },
          );
        reached = to;
      }
      await flush();
    }
  }

  /**
   * A list's items by `_id`: a dropped one is retracted, a new one inserted after the item before
   * it, and of the kept ones only those outside the longest run the base already orders move.
   */
  /**
   * A list of plain values, each its own identity (a row's id, say): a value the list drops is
   * retracted, a new one inserted after the value before it, and of the kept ones only those
   * outside the longest run the base already orders move. A value held twice is told apart by
   * its occurrence.
   */
  async #values(
    target: Ref<"sequence">,
    before: unknown,
    after: unknown,
    fresh: boolean,
  ): Promise<void> {
    const { editor } = this;
    const held = fresh ? [] : [...(await this.base.elements(target)).values()];
    const occurrences = (values: unknown[]) => {
      const seen = new Map<string, number>();
      return values.map((value) => {
        const spelled = convexKey(value);
        const count = seen.get(spelled) ?? 0;
        seen.set(spelled, count + 1);
        return `${count}:${spelled}`;
      });
    };
    const base = occurrences(array(before));
    const written = array(after);
    const keys = occurrences(written);
    const kept = new Set(keys);
    const elements = new Map<string, BaseElement>();
    for (const [index, key] of base.entries()) {
      const element = held[index];
      if (element !== undefined) elements.set(key, element);
    }
    for (const [key, { element }] of elements)
      if (!kept.has(key)) await editor.sequence.retract({ target, element });
    const order = ranks(elements.keys());
    const stays = stable(keys.flatMap((key) => order.get(key) ?? []));
    let at: PlacementAnchor<"sequence"> = { type: "start" };
    let rank = 0;
    for (const [index, key] of keys.entries()) {
      const element = elements.get(key);
      if (element === undefined) {
        const placed = await editor.sequence.insert({
          target,
          at,
          value: plain(written[index] ?? null),
        });
        at = { type: "after", anchor: placed.positionId };
      } else if (stays.has(rank++)) at = { type: "after", anchor: element.position };
      else {
        const placed = await editor.sequence.move({ target, element: element.element, at });
        at = { type: "after", anchor: placed.positionId };
      }
    }
  }

  async #list(
    target: Ref<"sequence">,
    item: MapShape,
    before: unknown,
    after: unknown,
    fresh: boolean,
  ): Promise<void> {
    const { editor } = this;
    const elements = fresh ? new Map<string, BaseElement>() : await this.base.elements(target);
    const previous = new Map(items(before).map((entry) => [entry.id ?? "", entry.value]));
    const written = items(after);
    const kept = new Set(written.flatMap(({ id }) => (id === undefined ? [] : [id])));
    for (const id of kept)
      if (!elements.has(id))
        throw new EmbeddedInvalidArgumentError(`A list item names _id ${id}, which it never held`);
    for (const [id, { element }] of elements)
      if (!kept.has(id)) await editor.sequence.retract({ target, element });
    const order = ranks(elements.keys());
    const stays = stable(
      written.flatMap(({ id }) => (id === undefined ? [] : (order.get(id) ?? []))),
    );
    let at: PlacementAnchor<"sequence"> = { type: "start" };
    let rank = 0;
    for (const { id, value } of written) {
      if (id === undefined) {
        const created = await this.#create(item, value);
        const placed = await editor.sequence.insert({ target, at, value: created });
        at = { type: "after", anchor: placed.positionId };
        continue;
      }
      const held = elements.get(id);
      if (held === undefined) continue;
      if (stays.has(rank++)) at = { type: "after", anchor: held.position };
      else {
        const placed = await editor.sequence.move({ target, element: held.element, at });
        at = { type: "after", anchor: placed.positionId };
      }
      if (held.item === undefined)
        throw new EmbeddedInvalidArgumentError(`A list item ${id} holds no object to edit`);
      // An item written as it was read authors nothing, and is not read again.
      const was = object(previous.get(id));
      if (convexKey(was) !== convexKey(value)) await this.#map(held.item, item, was, value, false);
    }
  }

  /**
   * A tree's nodes by `_id`, parents before children: each sibling array follows the list law
   * among the nodes that were already its parent's, a node under a new parent moves there, and a
   * dropped node is retracted with its subtree once every kept descendant has moved out of it.
   */
  async #tree(
    target: Ref<"tree">,
    item: MapShape,
    before: unknown,
    after: unknown,
    fresh: boolean,
  ): Promise<void> {
    const { editor } = this;
    const nodes = fresh ? new Map<string, BaseNode>() : await this.base.nodes(target);
    const previous = new Map<string, Record<string, unknown>>();
    const walk = [...forest(before)];
    for (let node = walk.pop(); node !== undefined; node = walk.pop()) {
      if (node.id !== undefined) previous.set(node.id, node.value);
      walk.push(...node.children);
    }
    const kept = new Set<string>();
    const all = [...forest(after)];
    for (let node = all.pop(); node !== undefined; node = all.pop()) {
      if (node.id !== undefined) {
        if (!nodes.has(node.id) || kept.has(node.id))
          throw new EmbeddedInvalidArgumentError(
            `A tree node names _id ${node.id}, which it never held`,
          );
        kept.add(node.id);
      }
      all.push(...node.children);
    }
    const order = ranks(nodes.keys());
    const pending: {
      parent: string | null;
      parentNode: NodeId<unknown> | null;
      siblings: Written[];
    }[] = [{ parent: null, parentNode: null, siblings: forest(after) }];
    for (let next = 0, level = pending[0]; level !== undefined; level = pending[++next]) {
      const { parent, parentNode, siblings } = level;
      const stays = stable(
        siblings.flatMap(({ id }) =>
          id !== undefined && nodes.get(id)?.parent === parent ? (order.get(id) ?? []) : [],
        ),
      );
      let at: PlacementAnchor<"tree"> = { type: "start" };
      let rank = 0;
      for (const sibling of siblings) {
        let placed: NodeId<unknown>;
        let id: string;
        if (sibling.id === undefined) {
          const created = await this.#create(item, sibling.value);
          const inserted = await editor.tree.insert({
            target,
            parent: parentNode,
            at,
            value: created,
          });
          at = { type: "after", anchor: inserted.positionId };
          placed = inserted.id;
          id = "";
        } else {
          id = sibling.id;
          const held = nodes.get(id);
          if (held === undefined) continue;
          placed = held.node;
          const ranked = held.parent === parent ? rank++ : -1;
          if (ranked >= 0 && stays.has(ranked)) at = { type: "after", anchor: held.position };
          else {
            const moved = await editor.tree.move({
              target,
              node: held.node,
              parent: parentNode,
              at,
            });
            at = { type: "after", anchor: moved.positionId };
          }
          if (held.item === undefined)
            throw new EmbeddedInvalidArgumentError(`A tree node ${id} holds no object to edit`);
          const was = previous.get(id) ?? {};
          if (convexKey(was) !== convexKey(sibling.value))
            await this.#map(held.item, item, was, sibling.value, false);
        }
        if (sibling.children.length > 0)
          pending.push({
            parent: id === "" ? "\u0000new" : id,
            parentNode: placed,
            siblings: sibling.children,
          });
      }
    }
    for (const [id, held] of nodes) {
      // A dropped node under a dropped parent goes with its parent's subtree.
      if (kept.has(id) || (held.parent !== null && !kept.has(held.parent))) continue;
      await editor.tree.retract({ target, node: held.node });
    }
  }
}

/** Appends one scalar to runs, extending the last when it is the next of the same write. */
function runOf(
  runs: ScalarRun<unknown>[],
  scalar: { operationId: OperationId<unknown>; scalarOffset: number },
): void {
  const open = runs.at(-1);
  if (
    open !== undefined &&
    open.operationId.key === scalar.operationId.key &&
    open.scalarOffset + open.count === scalar.scalarOffset
  ) {
    runs[runs.length - 1] = { ...open, count: open.count + 1 };
    return;
  }
  runs.push({ ...scalar, count: 1 });
}

type Mark = { from: number; to: number; key: string; value: unknown };

/** A rich text as written: its characters and marks, each mark's range checked. */
function rich(value: unknown): { text: string; marks: readonly Mark[] } {
  if (value === undefined || value === null) return { text: "", marks: [] };
  const fields = object(value);
  const text = fields["text"] ?? "";
  const marks = fields["marks"] ?? [];
  if (typeof text !== "string" || !Array.isArray(marks))
    throw new EmbeddedInvalidArgumentError("A rich text is written as { text, marks }.");
  const length = scalarLength(text);
  return {
    text,
    marks: marks.map((entry: unknown) => {
      const mark = object(entry);
      const { from, to, key, value: markValue } = mark;
      if (
        !Number.isSafeInteger(from) ||
        !Number.isSafeInteger(to) ||
        typeof key !== "string" ||
        (from as number) < 0 ||
        (to as number) > length ||
        (from as number) > (to as number)
      )
        throw new EmbeddedInvalidArgumentError(
          "A mark names a key and a range of the text's characters, from up to to.",
        );
      return { from: from as number, to: to as number, key, value: markValue };
    }),
  };
}

/**
 * A run of written characters: `length` base characters from `base` kept in place, or `length`
 * characters this write inserted at base index `anchor`. `at` is where the run starts in the
 * written text.
 */
type Piece =
  | { at: number; length: number; base: number }
  | { at: number; length: number; operationId: OperationId<unknown>; anchor: number };

/** Characters `from` up to `to` of one piece, which hold `wanted` of a key and held `had`. */
type Cut = { from: number; to: number; wanted: string | undefined; had: string | undefined };

type Change = Cut & { piece: Piece };

/** One key's value, its Convex index key, over characters `from` up to `to`. */
type Span = { from: number; to: number; value: string };

/**
 * Each key's marks as disjoint ascending spans, a later mark winning where marks of a key
 * overlap: a sweep over the marks' ends that keeps the covering marks in a heap by their order.
 */
function spans(marks: readonly Mark[]): Map<string, Span[]> {
  const byKey = new Map<string, { index: number; from: number; to: number; value: string }[]>();
  for (const [index, { from, to, key, value }] of marks.entries()) {
    if (from >= to) continue;
    const entry = { index, from, to, value: convexKey(value) };
    const held = byKey.get(key);
    if (held === undefined) byKey.set(key, [entry]);
    else held.push(entry);
  }
  const out = new Map<string, Span[]>();
  for (const [key, entries] of byKey) {
    const bounds = [...new Set(entries.flatMap(({ from, to }) => [from, to]))].sort(
      (left, right) => left - right,
    );
    const starts = [...entries].sort((left, right) => left.from - right.from);
    const covering: typeof entries = [];
    const found: Span[] = [];
    let next = 0;
    for (const [rank, from] of bounds.entries()) {
      const to = bounds[rank + 1];
      if (to === undefined) break;
      for (
        let entry = starts[next];
        entry !== undefined && entry.from <= from;
        entry = starts[next]
      ) {
        rise(covering, entry);
        next += 1;
      }
      for (let top = covering[0]; top !== undefined && top.to <= from; top = covering[0])
        sink(covering);
      const top = covering[0];
      if (top === undefined) continue;
      const last = found.at(-1);
      if (last !== undefined && last.to === from && last.value === top.value) last.to = to;
      else found.push({ from, to, value: top.value });
    }
    out.set(key, found);
  }
  return out;
}

/** Pushes onto a max-heap by `index`. */
function rise<T extends { index: number }>(heap: T[], entry: T): void {
  heap.push(entry);
  let at = heap.length - 1;
  for (let parent = (at - 1) >> 1; at > 0; parent = (at - 1) >> 1) {
    const above = heap[parent];
    if (above === undefined || above.index >= entry.index) break;
    heap[at] = above;
    at = parent;
  }
  heap[at] = entry;
}

/** Pops the top of a max-heap by `index`. */
function sink<T extends { index: number }>(heap: T[]): void {
  const last = heap.pop();
  if (last === undefined || heap.length === 0) return;
  let at = 0;
  for (;;) {
    let child = 2 * at + 1;
    const right = heap[child + 1];
    if (right !== undefined && right.index > (heap[child]?.index ?? -1)) child += 1;
    const below = heap[child];
    if (below === undefined || below.index <= last.index) break;
    heap[at] = below;
    at = child;
  }
  heap[at] = last;
}

/**
 * Characters `from` up to `to` cut wherever a span of `after` (written positions) or of
 * `before` (base positions, `shift` added to reach written ones) starts or ends, each cut with
 * the value each holds there. It reads only the spans overlapping the range.
 */
function cuts(
  from: number,
  to: number,
  after: readonly Span[],
  before: readonly Span[],
  shift: number,
): Cut[] {
  const wanted = overlapping(after, from, to, 0);
  const had = overlapping(before, from, to, shift);
  const bounds = [
    ...new Set([from, to, ...[...wanted, ...had].flatMap((span) => [span.from, span.to])]),
  ].sort((left, right) => left - right);
  const found: Cut[] = [];
  let left = 0;
  let right = 0;
  for (const [rank, start] of bounds.entries()) {
    const end = bounds[rank + 1];
    if (end === undefined) break;
    while ((wanted[left]?.to ?? Infinity) <= start) left += 1;
    while ((had[right]?.to ?? Infinity) <= start) right += 1;
    found.push({
      from: start,
      to: end,
      wanted: valueAt(wanted[left], start),
      had: valueAt(had[right], start),
    });
  }
  return found;
}

function valueAt(span: Span | undefined, at: number): string | undefined {
  return span !== undefined && span.from <= at ? span.value : undefined;
}

/** The spans overlapping `from` up to `to` once `shift` is added, clipped to it. */
function overlapping(held: readonly Span[], from: number, to: number, shift: number): Span[] {
  let low = 0;
  let high = held.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((held[middle]?.to ?? 0) + shift <= from) low = middle + 1;
    else high = middle;
  }
  const found: Span[] = [];
  for (let span = held[low]; span !== undefined && span.from + shift < to; span = held[++low])
    found.push({
      from: Math.max(from, span.from + shift),
      to: Math.min(to, span.to + shift),
      value: span.value,
    });
  return found;
}

/** A tree node as written: its `_id`, its own keys, and its children in order. */
type Written = { id: string | undefined; value: Record<string, unknown>; children: Written[] };

/** A tree's nodes as written, parents before children, without recursion. */
function forest(value: unknown): Written[] {
  const roots: Written[] = [];
  const pending: { entries: unknown; into: Written[] }[] = [{ entries: value, into: roots }];
  for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
    for (const { id, value: fields } of items(next.entries)) {
      const { children, ...rest } = fields;
      const node: Written = { id, value: rest, children: [] };
      next.into.push(node);
      pending.push({ entries: children ?? [], into: node.children });
    }
  }
  return roots;
}

/** A list's items as written: each object's `_id`, when it names one, and its other keys. */
function items(value: unknown): { id: string | undefined; value: Record<string, unknown> }[] {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value))
    throw new EmbeddedInvalidArgumentError("A list or tree field is written as an array.");
  return value.map((entry: unknown) => {
    const fields = object(entry);
    const { _id: id, ...rest } = fields;
    if (id !== undefined && typeof id !== "string")
      throw new EmbeddedInvalidArgumentError("A list item's _id is the string it was read with.");
    return { id, value: rest };
  });
}

/** Each key's position in `keys`. */
function ranks(keys: Iterable<string>): Map<string, number> {
  const ranked = new Map<string, number>();
  for (const key of keys) ranked.set(key, ranked.size);
  return ranked;
}

/**
 * The ranks, among the kept items in written order, that stay where the base put them: the
 * longest run increasing in base position, patience sorted in O(n log n).
 */
function stable(positions: readonly number[]): ReadonlySet<number> {
  const tails: number[] = [];
  const links: number[] = Array.from({ length: positions.length }, () => -1);
  for (let rank = 0; rank < positions.length; rank += 1) {
    const position = positions[rank] ?? 0;
    let low = 0;
    let high = tails.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((positions[tails[middle] ?? 0] ?? 0) < position) low = middle + 1;
      else high = middle;
    }
    if (low > 0) links[rank] = tails[low - 1] ?? -1;
    tails[low] = rank;
  }
  const run = new Set<number>();
  for (let rank = tails.at(-1) ?? -1; rank >= 0; rank = links[rank] ?? -1) run.add(rank);
  return run;
}

function array(value: unknown): unknown[] {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value))
    throw new EmbeddedInvalidArgumentError("A list is written as an array.");
  return value;
}

function object(value: unknown): Record<string, unknown> {
  if (value === undefined || value === null) return {};
  const found = record(value);
  if (found === undefined || Array.isArray(value))
    throw new EmbeddedInvalidArgumentError("A document or item is written as an object.");
  return found;
}

function empty(shape: Exclude<Shape, { kind: "value" }>): unknown {
  switch (shape.kind) {
    case "text":
      return shape.marks === true ? { text: "", marks: [] } : "";
    case "count":
      return 0;
    case "set":
    case "list":
    case "tree":
      return [];
    case "cell":
      return null;
    case "map":
      return {};
  }
}

/** A written JSON value as a field value: a Convex value the plan checks as it stages it. */
function plain(value: unknown): FieldValue<unknown> {
  return value as FieldValue<unknown>;
}

/** The base scalar a read located at `index`; a diff naming one past the base is refused. */
function scalarAt(
  located: ReadonlyMap<number, ScalarSelector<unknown>>,
  index: number,
): ScalarSelector<unknown> {
  const scalar = located.get(index);
  if (scalar === undefined)
    throw new EmbeddedInvalidArgumentError(`A text diff names index ${index} past its base.`);
  return scalar;
}

function narrow<K extends ContainerKind>(ref: Ref, kind: K): Ref<K> {
  if (ref.kind !== kind)
    throw new EmbeddedInvalidArgumentError(
      `A ${kind} is written where the field holds a ${ref.kind}`,
    );
  return ref as Ref<K>;
}

/** A value's Convex index key: equal exactly when Convex holds the values equal. */
function convexKey(value: unknown): string {
  return valueKey(mergeValue(value ?? null));
}
