import { Frame, idText, ROOT, operationGroup, operationOrdinal } from "../../merge/frame";
import { groupActor, groupCounter } from "../../merge/identity";
import { Materialized, type TreeNode } from "../../merge/materialize";
import type { ContainerKind, MergeScalar, Operation, Priority } from "../../merge/model";
import { comparePriority, compareText } from "../../merge/priority";
import { type Observation, State, scalarKey } from "../../merge/state";
import type { Doc, QueryCtx } from "../server";
import { Arena } from "./arena";
import { Fields, type Tail } from "./field";
import { Held } from "./held";
import { Key, TAG } from "./key";
import { Lookup } from "./lookup";
import { type Placed, Window } from "./marks";
import { Order, Unindexable } from "./order";
import { Finding, Tree, type TreeRead } from "./tree";
import { Paths } from "../../merge/clock";
import { Nodes } from "./nodes";

/**
 * A tree's pages with `written` over them and `removed` gone: what a fold would leave. The written
 * positions and each read's ranges are walked as two ordered streams, so a read costs its ranges
 * and the written pages, never their product.
 */
const overlay = (
  read: TreeRead,
  written: ReadonlyMap<string, Uint8Array>,
  removed: ReadonlySet<string>,
): TreeRead => {
  const positions = [...written.keys()].toSorted(compareText);
  return async (ranges) => {
    const pages = new Map([...(await read(ranges))].filter(([position]) => !removed.has(position)));
    const ordered = ranges.toSorted(([left], [right]) => compareText(left, right));
    let at = 0;
    for (const [first, last] of ordered) {
      while (at < positions.length && (positions[at] ?? "") < first) at += 1;
      for (let next = at; next < positions.length; next += 1) {
        const position = positions[next] ?? "";
        if (position > last) break;
        const bytes = written.get(position);
        if (bytes !== undefined) pages.set(position, bytes.slice().buffer);
      }
    }
    return pages;
  };
};

/** Every container `value` names. */
const references = (value: MergeScalar): string[] => {
  switch (value.type) {
    case "container":
      return [value.containerId];
    case "array":
      return value.items.flatMap(references);
    case "object":
      return value.entries.flatMap((entry) => references(entry.value));
    default:
      return [];
  }
};

/** An operation id as its group and ordinal. */
const placeOf = (id: string) => ({ group: operationGroup(id), ordinal: operationOrdinal(id) });

const priorityOf = (held: Held): Priority => {
  const group = operationGroup(held.id);
  return [held.height, groupActor(group), groupCounter(group), BigInt(operationOrdinal(held.id))];
};

/** The operation `held` keeps, as the readable model reads it. */
const operationOf = (held: Held): Operation => {
  const { group, ordinal } = placeOf(held.id);
  const [operation] = Frame.readable(group, [[ordinal, held.operation]]);
  if (operation === undefined) throw new Finding(`arena operation ${idText(held.id)} is malformed`);
  return operation;
};

const valueOf = (held: Held): MergeScalar => {
  const operation = operationOf(held);
  if (!("value" in operation))
    throw new Finding(`arena operation ${idText(held.id)} holds no value`);
  return operation.value;
};

/**
 * A field's value without its history: every container its root reaches, read from the values
 * index and order its newest checkpoint's arena keeps, with the unfolded tail applied in memory as
 * the next fold would apply it. A map or set reads its own scope of the index, a cell or count its
 * entry, a sequence or text the rendered items of its order, and a tree the operations its own
 * scope holds, so the read costs what renders and a logarithmic factor, or a tree's operations,
 * never the history behind it.
 *
 * Every answer is `undefined` where the arena cannot give it — a checkpoint without a values
 * index, a tail the index cannot keep, a page that is not what its parent names, or a reference
 * whose create the index does not hold in the referring group — which admitted history never
 * leaves, so the caller answers it as a broken invariant.
 */
export class View {
  private readonly values: Lookup;
  private readonly order: Order;

  /** The view of a values index rooted at `root`, its pages and its order's read as given. */
  constructor(
    private readonly root: string,
    private readonly read: TreeRead,
    order: TreeRead,
  ) {
    this.values = new Lookup(root, read);
    this.order = new Order(this.values, order);
  }

  static async open(
    ctx: QueryCtx,
    field: Doc<"fields">,
    given?: Tail,
    arenas = new Arena(ctx),
  ): Promise<View | undefined> {
    const tail = given ?? (await new Fields(ctx, arenas).tail(field));
    const stood =
      tail.stood?.root ??
      (tail.checkpoint === undefined ? undefined : Arena.root(tail.checkpoint.arena));
    const nodes = new Nodes(ctx, field, new Paths());
    const placed = await View.#answer(() => arenas.placements(field, tail.frames, nodes, tail));
    if (placed === undefined) return undefined;
    // A field with no checkpoint has no arena pages: its view is its tail alone, read from nothing.
    const none: TreeRead = async () => new Map();
    const stored =
      stood === undefined
        ? { values: none, order: none }
        : tail.stood === undefined
          ? { values: arenas.read(field._id, "values"), order: arenas.read(field._id, "order") }
          : {
              values: arenas.at(field._id, "values", tail.stood.cursor),
              order: arenas.at(field._id, "order", tail.stood.cursor),
            };
    const applied = await View.#answer(() =>
      Arena.step(
        { values: stood?.values ?? Tree.empty, count: stood?.count ?? 0 },
        placed,
        stored,
        nodes,
      ),
    );
    if (applied === undefined) return undefined;
    const read = overlay(stored.values, applied.update.written, new Set(applied.update.removed));
    return new View(applied.update.root, read, overlay(stored.order, applied.order, new Set()));
  }

  static async #answer<T>(read: () => Promise<T>): Promise<T | undefined> {
    try {
      return await read();
    } catch (error) {
      if (error instanceof Unindexable || error instanceof Finding) return undefined;
      throw error;
    }
  }

  /** The field's value, its root a `kind`, a text `shape` declares rich read with its marks. */
  value(kind: ContainerKind, shape?: unknown): Promise<unknown> {
    return View.#answer(async () => new Materialized(await this.table(kind)).project(ROOT, shape));
  }

  /**
   * Every container the field's root reaches, observed, with the placement each list element and
   * tree node renders at; `undefined` where the arena cannot answer.
   */
  structured(kind: ContainerKind): Promise<
    | {
        table: Record<string, Observation>;
        placements: Record<string, string>;
        carried: Record<string, Record<string, string[]>>;
      }
    | undefined
  > {
    return View.#answer(async () => await this.structure(kind));
  }

  /** Every container the field's root reaches, observed; it throws where the arena cannot answer. */
  async table(kind: ContainerKind): Promise<Record<string, Observation>> {
    return (await this.structure(kind)).table;
  }

  /**
   * Every container the field's root reaches, observed, and the placement each list element and
   * tree node renders at, which a document's diff anchors on; it throws where the arena cannot
   * answer.
   */
  async structure(kind: ContainerKind): Promise<{
    table: Record<string, Observation>;
    placements: Record<string, string>;
    carried: Record<string, Record<string, string[]>>;
  }> {
    const table: Record<string, Observation> = {};
    const placements: Record<string, string> = {};
    const carried: Record<string, Record<string, string[]>> = {};
    const kinds = new Map<string, ContainerKind>();
    const pending: [string, ContainerKind][] = [[ROOT, kind]];
    for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
      const [container, of] = next;
      if (container in table) continue;
      const { observation, owners, placed, keys } = await this.#observe(container, of);
      table[container] = observation;
      if (keys !== undefined && Object.keys(keys).length > 0) carried[container] = keys;
      for (const [item, placement] of placed ?? []) placements[item] = placement;
      for (const [owner, value] of owners) {
        for (const reference of references(value)) {
          const created = await this.#created(owner, reference);
          kinds.set(reference, created);
          pending.push([reference, created]);
        }
      }
    }
    // An entry holds one operation, so a reference in its value reads its kind from the create
    // the traversal found, as decoding the whole group would.
    const kinded = (value: MergeScalar): MergeScalar => {
      switch (value.type) {
        case "container":
          return { ...value, kind: kinds.get(value.containerId) ?? value.kind };
        case "array":
          return { ...value, items: value.items.map(kinded) };
        case "object":
          return {
            ...value,
            entries: value.entries.map((entry) => ({ ...entry, value: kinded(entry.value) })),
          };
        default:
          return value;
      }
    };
    const node = (each: TreeNode<MergeScalar>): TreeNode<MergeScalar> => ({
      ...each,
      value: kinded(each.value),
      children: each.children.map(node),
    });
    const observed = (observation: Observation): Observation => {
      switch (observation.kind) {
        case "cell":
          return observation.assigned
            ? { ...observation, value: kinded(observation.value) }
            : observation;
        case "map":
          return {
            ...observation,
            entries: observation.entries.map((entry) => ({ ...entry, value: kinded(entry.value) })),
          };
        case "set":
          return { ...observation, values: observation.values.map(kinded) };
        case "sequence":
          return {
            ...observation,
            elements: observation.elements.map((element) => ({
              ...element,
              value: kinded(element.value),
            })),
          };
        case "text":
          return {
            ...observation,
            marks: observation.marks.map((mark) => ({ ...mark, value: kinded(mark.value) })),
          };
        case "tree":
          return { ...observation, roots: observation.roots.map(node) };
        default:
          return observation;
      }
    };
    return {
      table: Object.fromEntries(
        Object.entries(table).map(([container, observation]) => [container, observed(observation)]),
      ),
      placements,
      carried,
    };
  }

  /**
   * The kind of the container `reference` that the operation `owner` publishes: its create must be
   * in `owner`'s group, as admission holds every publication to.
   */
  async #created(owner: string, reference: string): Promise<ContainerKind> {
    const payload = await this.values.get(Key.operation(reference));
    const [held] = payload === undefined ? [] : await this.#decode(payload);
    const create = held === undefined ? undefined : operationOf(held);
    if (create?.type !== "containerCreate" || placeOf(owner).group !== placeOf(reference).group) {
      throw new Unindexable(`reference ${reference} from ${owner}`);
    }
    return create.kind;
  }

  /** The live contributions each key of `container`'s `tag` scope holds, in key order. */
  async #scope(
    tag: typeof TAG.map | typeof TAG.set,
    container: string,
  ): Promise<[string, Held[]][]> {
    const scope = await Tree.scan(this.root, Key.scope(tag, container), this.read);
    return await Promise.all(
      scope.map(async ([key, payload]): Promise<[string, Held[]]> => [
        tag === TAG.map ? Key.name(key) : key,
        await this.#decode(payload),
      ]),
    );
  }

  /** The operations a values entry holds, each with its bytes whole. */
  async #decode(payload: Uint8Array): Promise<Held[]> {
    return await Promise.all(
      Held.decode(payload).map((held) => held.whole((key) => this.values.get(key))),
    );
  }

  static #best(held: readonly Held[]): Held | undefined {
    return held.reduce<Held | undefined>(
      (best, each) =>
        best === undefined || comparePriority(priorityOf(best), priorityOf(each)) < 0 ? each : best,
      undefined,
    );
  }

  /** One container's observation, and the value each operation that renders one publishes. */
  async #observe(
    container: string,
    kind: ContainerKind,
  ): Promise<{
    observation: Observation;
    owners: [string, MergeScalar][];
    placed?: [string, string][];
    keys?: Record<string, string[]>;
  }> {
    switch (kind) {
      case "cell": {
        const payload = await this.values.get(Key.cell(container));
        const best = payload === undefined ? undefined : View.#best(await this.#decode(payload));
        if (best === undefined) return { observation: { kind, assigned: false }, owners: [] };
        const value = valueOf(best);
        return { observation: { kind, assigned: true, value }, owners: [[best.id, value]] };
      }
      case "count": {
        const payload = await this.values.get(Key.count(container));
        const value = Arena.count(payload);
        return { observation: { kind, value }, owners: [] };
      }
      case "map": {
        const owners: [string, MergeScalar][] = [];
        const entries: { key: string; value: MergeScalar }[] = [];
        for (const [key, held] of await this.#scope(TAG.map, container)) {
          const best = View.#best(held);
          if (best === undefined) continue;
          const value = valueOf(best);
          owners.push([best.id, value]);
          entries.push({ key, value });
        }
        entries.sort((left, right) => compareText(left.key, right.key));
        return { observation: { kind, entries }, owners };
      }
      case "set": {
        const owners: [string, MergeScalar][] = [];
        const members = new Map<string, MergeScalar>();
        for (const [, held] of await this.#scope(TAG.set, container)) {
          for (const each of held) {
            const value = valueOf(each);
            owners.push([each.id, value]);
            members.set(scalarKey(value), value);
          }
        }
        const values = [...members]
          .toSorted(([left], [right]) => compareText(left, right))
          .map(([, value]) => value);
        return { observation: { kind, values }, owners };
      }
      case "sequence": {
        const length = await this.order.length(container);
        const owners: [string, MergeScalar][] = [];
        const elements: { id: string; value: MergeScalar }[] = [];
        const placed: [string, string][] = [];
        for (const { element, placement, value } of await this.order.elements(
          container,
          0,
          length,
        )) {
          placed.push([element, placement]);
          const payload =
            value === undefined ? await this.values.get(Key.operation(element)) : undefined;
          const [held] = payload === undefined ? [] : await this.#decode(payload);
          const rendered = value ?? (held === undefined ? undefined : valueOf(held));
          if (rendered === undefined) throw new Finding(`sequence element ${element} is missing`);
          owners.push([element, rendered]);
          elements.push({ id: element, value: rendered });
        }
        return { observation: { kind, elements }, owners, placed };
      }
      case "text": {
        const length = await this.order.length(container);
        const rendered = await this.order.marked(container, 0, length);
        const marks = new Map<string, Placed>();
        for (const id of new Set(rendered.flatMap((each) => each.marks))) {
          const payload = await this.values.get(Key.mark(container, id));
          const [held] = payload === undefined ? [] : await this.#decode(payload);
          const operation = held === undefined ? undefined : operationOf(held);
          if (
            held?.window === undefined ||
            (operation?.type !== "textMarkAssign" && operation?.type !== "textMarkRetract")
          ) {
            throw new Finding(`arena mark ${idText(id)} is malformed`);
          }
          marks.set(id, {
            id,
            priority: priorityOf(held),
            key: operation.key,
            value: operation.type === "textMarkAssign" ? operation.value : undefined,
            scalars: new Set(operation.scalarIds),
            window: Window.decode(held.window),
          });
        }
        return {
          observation: {
            kind,
            text: await this.order.text(container, 0, length),
            scalars: rendered.map(({ scalar }) => scalar),
            marks: Window.render(rendered, marks),
          },
          owners: [],
          keys: Window.carried(rendered, marks),
        };
      }
      case "tree": {
        const scope = await Tree.scan(this.root, Key.scope(TAG.tree, container), this.read);
        const operations = (
          await Promise.all(scope.map(async ([, payload]) => await this.#decode(payload)))
        )
          .flat()
          .map((held) => {
            const { group } = placeOf(held.id);
            return {
              group: {
                id: group,
                actorId: groupActor(group),
                counter: groupCounter(group).toString(10),
                operations: [],
              },
              operation: operationOf(held),
              priority: priorityOf(held),
            };
          });
        const { roots, placements } = State.tree(operations);
        const owners: [string, MergeScalar][] = [];
        const pending = [...roots];
        for (let node = pending.pop(); node !== undefined; node = pending.pop()) {
          owners.push([node.id, node.value]);
          pending.push(...node.children);
        }
        const placed = [...placements].flatMap(([node, placement]): [string, string][] =>
          placement === undefined ? [] : [[node, placement]],
        );
        return { observation: { kind, roots }, owners, placed };
      }
    }
  }
}
