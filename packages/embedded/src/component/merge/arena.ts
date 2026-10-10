import { ClockTrie, Context, MissingNode, Paths, resolveWitness } from "../../merge/clock";
import type { Tail } from "./field";
import { Unanswerable } from "./history";
import { Rows } from "./rows";
import { Nodes } from "./nodes";
import { binary, buffer, unbinary, unbuffer } from "../../merge/identity";
import type { Operation } from "../../merge/model";
import { encodeAuthored } from "../../merge/operation";
import { Frame, Update } from "../../merge/frame";
import { Finding, Tree, type TreeRead, type TreeUpdate } from "./tree";
import { Held } from "./held";
import { Key, TAG } from "./key";
import { Lookup } from "./lookup";
import { Window } from "./marks";
import { Order, Unindexable } from "./order";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { hostedError } from "../../lib/error";
import { inadmissible } from "../../merge/inadmissible";
import { Live, type LivePage } from "./live";
import { Measure, type Tally } from "./measure";
import { comparePriority } from "../../merge/priority";
import type { Priority } from "../../merge/model";
import { scalar } from "../../merge/frame";
import {
  decodeOperationText,
  idText,
  operationAt,
  operationGroup,
  operationOrdinal,
} from "../../merge/frame.js";
import { groupActor, groupCounter } from "../../merge/identity.js";

/** One frame placed: the height its witness resolved to and the context it rebuilt. */
export interface Placement {
  readonly frame: Frame;
  readonly height: bigint;
  readonly context: Context;
}

/** The roots a checkpoint names: each tree's top node digest, and its group count. */
export interface ArenaRoot {
  readonly values: string;
  readonly causal: string;
  readonly count: number;
}

/** An arena root as a checkpoint or a `roots` row stores it, its digests as bytes. */
export interface StoredRoot {
  readonly values: ArrayBuffer;
  readonly causal: ArrayBuffer;
  readonly count: number;
}

export type ArenaTree = "values" | "order" | "root";

/** The values index after a slice, and the order pages it writes beside it. */
export interface ArenaValues {
  readonly update: TreeUpdate;
  readonly order: ReadonlyMap<string, Uint8Array>;
  /** What the slice changed in each container's tally, when it was asked to count. */
  readonly tallies?: ArenaTallies;
}

/**
 * How a slice moves its containers' tallies: by how much for a map, set, cell, count or tree,
 * read off the slots it changes, and what a sequence or text now renders, read off its order.
 */
export interface ArenaTallies {
  readonly deltas: ReadonlyMap<string, Tally>;
  readonly sizes: ReadonlyMap<string, Tally>;
}

export interface ArenaPage {
  readonly tree: ArenaTree;
  readonly position: string;
  readonly bytes: ArrayBuffer;
  /** The row the fold read at this position, replaced in place; absent for a new position. */
  readonly id?: Id<"arenaPages">;
}

/** A slot's payload on one side of a slice, and how to read the pieces its contributions keep. */
interface Slotted {
  readonly payload: Uint8Array | undefined;
  readonly read: (key: string) => Promise<Uint8Array | undefined>;
}

/** A slot whose change moves its container's tally: a map key, a cell, a set member or a count. */
interface Slot {
  readonly kind: "cell" | "map" | "set" | "count";
  readonly container: string;
  /** A map key's name. */
  readonly name?: string;
}

type Apply = (held: Uint8Array | undefined) => Uint8Array | undefined;

/** A fold's arena: the root it publishes and the pages it writes. */
export interface ArenaFold {
  readonly root: ArenaRoot;
  readonly tallies: ArenaTallies;
  readonly pages: ArenaPage[];
  readonly removed: {
    readonly tree: ArenaTree;
    readonly position: string;
    readonly id: Id<"arenaPages">;
  }[];
}

/** An operation id, as the identity of the group it belongs to and its place there. */
const identity = (id: string) => {
  if (decodeOperationText(id) === undefined)
    throw new Finding(`arena operation ${idText(id)} is malformed`);
  const group = operationGroup(id);
  return {
    group,
    actor: groupActor(group),
    counter: groupCounter(group),
    ordinal: operationOrdinal(id),
  };
};

/**
 * The materialized state of one field (C2): what every read, replay and image answers from. Each
 * push applies the groups it places to it, so it is never rebuilt from history. Each tree is a
 * {@link Tree}: pages keyed by position whose shape is a function of the set of entries alone, so
 * every delivery order and fold cadence of one history publishes the same root. Pages are rows
 * keyed by position, so a fold reads its touched pages in a few ranges and rewrites them in place.
 */

export class Arena<Ctx extends QueryCtx = QueryCtx> {
  constructor(
    private readonly ctx: Ctx,
    private readonly live = new Live(),
  ) {}

  /**
   * The placement `frame` would take on the field, unplaced: its witness rebuilt against the rows
   * of the groups it names. Refuses it, typed, when its witness does not resolve there.
   */
  async resolved(
    field: Doc<"fields">,
    frame: Frame,
  ): Promise<{ readonly height: bigint; readonly context: Context }> {
    return await Arena.#resolve(
      await Rows.open(this.ctx, field, binary(frame.lineage), [frame]),
      frame,
    );
  }

  static async #resolve(
    rows: Rows,
    frame: Frame,
  ): Promise<{ readonly height: bigint; readonly context: Context }> {
    try {
      const resolved = await rows.nodes.run(() =>
        resolveWitness(
          frame.witness,
          { lineage: frame.lineage },
          frame.root,
          (id) => rows.height(id),
          (id) => rows.cut(id),
          rows.paths,
        ),
      );
      if ("refused" in resolved) throw inadmissible(resolved.refused);
      return resolved;
    } catch (error) {
      if (error instanceof Unanswerable) throw Arena.#unanswerable(frame);
      throw error;
    }
  }

  /**
   * The cut `frame`'s author stood on, as the field keeps it: the newest kept root whose log every
   * group of the author's context holds, with the context's groups placed after it as frames to
   * apply on top. It walks the field's groups back from the newest only until such a root, so it
   * reads the groups placed since the author's cut and a log factor, never the history before.
   * `undefined` when the context reaches past every kept root: its cut's state is collected.
   * Refuses the frame, typed, when it does not resolve on the field.
   */
  async cut(field: Doc<"fields">, frame: Frame): Promise<Tail | undefined> {
    const rows = await Rows.open(this.ctx, field, binary(frame.lineage), [frame]);
    const { context } = await Arena.#resolve(rows, frame);
    const counts = await rows.nodes.run(() => {
      const trie = context.trie();
      return { trie, size: BigInt(trie.size) + trie.total };
    });
    const holds = (groupId: string) =>
      rows.nodes.run(() => {
        const { actor, counter } = identity(operationAt(groupId, 0));
        return (counts.trie.get(unbinary(actor))?.counter ?? -1n) >= counter;
      });
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", field._id))
      .order("desc")
      .take(1);
    let placed = BigInt(checkpoint?.arena.count ?? 0);
    let held = counts.size;
    // A context holding none of the field's groups stands on the empty field, which nothing holds.
    const empty = {
      checkpoint,
      frames: [],
      heights: new Map<string, bigint>(),
      stood: { root: { values: Tree.empty, causal: Tree.empty, count: 0 }, cursor: 0n },
    };
    if (held === 0n && placed > 0n) return empty;
    if (held === placed) return { checkpoint, frames: [], heights: new Map() };
    // Collection keeps the log above its floor and every root from the newest at or below it, so
    // a cut at or above the floor has its root and the frames past it.
    const floor = (
      await this.ctx.db
        .query("floors")
        .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
        .unique()
    )?.through;
    const after: Doc<"groups">[] = [];
    let last: bigint | undefined;
    let through: bigint | undefined;
    for await (const group of this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", field._id))
      .order("desc")) {
      const cursor = group.appendCursor;
      if (typeof cursor !== "bigint")
        throw hostedError("EMBEDDED_INVARIANT", "A cut is read inside the push that placed it.");
      // Every group at or below `cursor` is the author's once as many remain as it holds there.
      if (cursor !== last && held === placed) {
        through = cursor;
        break;
      }
      // Below the floor, the cut the author stood on is collected.
      if (floor !== undefined && cursor <= floor) return undefined;
      last = cursor;
      placed -= 1n;
      if (await holds(unbuffer(group.groupId))) {
        held -= 1n;
        after.push(group);
      }
    }
    // Walked past every group, the author's cut is the empty field and every group it holds.
    const root =
      through === undefined
        ? empty.stood
        : await this.ctx.db
            .query("roots")
            .withIndex("by_fieldid_and_through", (q) =>
              q.eq("fieldId", field._id).eq("through", through),
            )
            .first();
    if (root === null || typeof root.cursor !== "bigint") return undefined;
    after.reverse();
    const frames: Frame[] = [];
    const heights = new Map<string, bigint>();
    const decoded = new Map<string, ReadonlyMap<string, Frame> | null>();
    for (const group of after) {
      const effectId = unbuffer(group.effectId);
      let carried = decoded.get(effectId);
      if (carried === undefined) {
        const effect = await this.ctx.db
          .query("effects")
          .withIndex("by_fieldid_and_effectid", (q) =>
            q.eq("fieldId", field._id).eq("effectId", group.effectId),
          )
          .unique();
        carried = effect && Arena.#byGroup(Update.decode(new Uint8Array(effect.bytes)).frames);
        decoded.set(effectId, carried);
      }
      const groupId = unbuffer(group.groupId);
      const placedFrame = carried?.get(groupId);
      if (placedFrame === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "A placed group's effect does not carry it.");
      frames.push(placedFrame);
      heights.set(groupId, group.height);
    }
    return {
      checkpoint,
      frames,
      heights,
      stood: "fieldId" in root ? { root: Arena.root(root.root), cursor: root.cursor } : root,
    };
  }

  /** Each frame by its group, the first of an update's frames for a group it carries twice. */
  static #byGroup(this: void, frames: readonly Frame[]): ReadonlyMap<string, Frame> {
    const byGroup = new Map<string, Frame>();
    for (const frame of frames)
      if (!byGroup.has(frame.group.id)) byGroup.set(frame.group.id, frame);
    return byGroup;
  }

  /** The rows of the groups a frame names cannot answer: every placed group's row carries them. */
  static #unanswerable(frame: Frame) {
    return hostedError(
      "EMBEDDED_INVARIANT",
      `The rows of the groups ${idText(frame.group.id)} names cannot resolve it.`,
    );
  }

  /**
   * Each frame's placement as the field recorded it: its group row's height and the context its
   * root names, read from the `contexts` row of that root once per root.
   */
  async placements(
    field: Doc<"fields">,
    frames: readonly Frame[],
    nodes: Nodes,
    given?: Pick<Tail, "heights" | "contexts">,
  ): Promise<{ readonly frame: Frame; readonly height: bigint; readonly context: Context }[]> {
    const contexts = new Map<string, Context>();
    const placed = [];
    for (const frame of frames) {
      const carried = given?.contexts?.get(frame.group.id);
      const height = given?.heights.get(frame.group.id);
      if (carried !== undefined && height !== undefined) {
        // Opened through these nodes, so a walk of it loads its branches where this read looks.
        const context = frame.group.operations.some(Arena.#knowing)
          ? Context.of(ClockTrie.stored(carried.trie().summary, nodes.paths))
          : Context.unread;
        placed.push({ frame, height, context });
        continue;
      }
      // Only a contribution or a mark asks what its author saw; any other frame's placement is
      // its height alone, so a text typed a group a keystroke reads no context per keystroke.
      if (height !== undefined && !frame.group.operations.some(Arena.#knowing)) {
        placed.push({ frame, height, context: Context.unread });
        continue;
      }
      const placedAt =
        height ??
        (
          await this.ctx.db
            .query("groups")
            .withIndex("by_fieldid_and_groupid", (q) =>
              q.eq("fieldId", field._id).eq("groupId", buffer(frame.group.id)),
            )
            .unique()
        )?.height;
      if (placedAt === undefined)
        throw new Finding(`arena frame ${idText(frame.group.id)} has no group row`);
      let context = contexts.get(frame.root);
      if (context === undefined) {
        const trie = (
          await this.ctx.db
            .query("contexts")
            .withIndex("by_fieldid_and_root", (q) =>
              q.eq("fieldId", field._id).eq("root", buffer(frame.root)),
            )
            .unique()
        )?.trie;
        if (trie === undefined)
          throw new Finding(`arena frame ${idText(frame.group.id)} has no context`);
        context = Context.of(ClockTrie.stored(new Uint8Array(trie), nodes.paths));
        contexts.set(frame.root, context);
      }
      placed.push({ frame, height: placedAt, context });
    }
    return placed;
  }

  /** Whether folding `operation` reads what its author saw. */
  static #knowing(this: void, operation: Operation): boolean {
    switch (operation.type) {
      case "cellAssign":
      case "mapAssign":
      case "mapRetract":
      case "setAdd":
      case "setRetract":
      case "textMarkAssign":
      case "textMarkRetract":
        return true;
      default:
        return false;
    }
  }

  /** The causal page: the summary of the field's clock trie, which files every branch beneath. */
  static causal(clock: ArrayBuffer): { digest: string; bytes: ArrayBuffer } {
    return { digest: Tree.digest(new Uint8Array(clock)), bytes: clock };
  }

  /**
   * The values index after the groups `placed` (in the order the field placed them, each with its
   * height) are applied: every cell, map key and set member keeps its live contributions — none a
   * retraction or a later contribution to the slot saw — every count its sum, every create and
   * ordered operation its own entry, and every sequence and text container its {@link Order}.
   * An ordering operation naming what its container's order does not hold, which admitted
   * history never carries, is a broken invariant.
   */
  static async values(
    root: string,
    placed: readonly {
      readonly frame: Frame;
      readonly height: bigint;
      readonly context: Context;
    }[],
    read: { readonly values: TreeRead; readonly order: TreeRead },
    before = 0,
    counting = false,
  ): Promise<ArenaValues> {
    const steps = new Map<string, Apply[]>();
    const slots = new Map<string, Slot>();
    const deltas = new Map<string, Tally>();
    const tally = (container: string, keys: number, items: number, bytes: number) => {
      const held = deltas.get(container) ?? { keys: 0, items: 0, bytes: 0 };
      deltas.set(container, {
        keys: held.keys + keys,
        items: held.items + items,
        bytes: held.bytes + bytes,
      });
    };
    const ordered = new Map<string, boolean>();
    // A mark freezes its window where it is placed in the order, after what precedes it there.
    const marks = new Map<
      string,
      {
        readonly operation: Extract<Operation, { type: "textMarkAssign" | "textMarkRetract" }>;
        readonly held: Held;
        readonly knows: (operation: string) => boolean;
      }
    >();
    const wanted = new Set<string>();
    const step = (key: string, apply: Apply, slot?: Slot) => {
      if (slot !== undefined) slots.set(key, slot);
      const held = steps.get(key);
      if (held === undefined) steps.set(key, [apply]);
      else held.push(apply);
    };
    for (const { frame, height, context } of placed) {
      const { group } = frame;
      // A context is read back as far as it is walked: a branch not loaded yet is named, and the
      // caller loads what this pass named and asks again.
      const seen = {
        get: (actor: string) => {
          try {
            return context.trie().get(unbinary(actor))?.counter;
          } catch (error) {
            if (!(error instanceof MissingNode)) throw error;
            for (const key of error.keys) wanted.add(key);
            return undefined;
          }
        },
      };
      for (const [ordinal, operation] of group.operations.entries()) {
        const authored = frame.operations[ordinal];
        if (authored === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "A frame reads an operation it does not carry.");
        const { inline, count, pieces } = Held.pieces(operation.id, encodeAuthored(authored));
        for (const [key, piece] of pieces) steps.set(key, [() => piece]);
        const held = new Held(height, operation.id, inline, count);
        // What this operation's author saw: its group's earlier operations and its context.
        const knows = (id: string) => {
          const { group: owner, actor, counter, ordinal: at } = identity(id);
          return (owner === group.id && at < ordinal) || (seen.get(actor) ?? -1n) >= counter;
        };
        const saw = (other: Held) => knows(other.id);
        const live = (keep: boolean) => (payload: Uint8Array | undefined) => {
          const next = (payload === undefined ? [] : Held.decode(payload)).filter(
            (other) => !saw(other),
          );
          if (keep) next.push(held);
          return next.length === 0 ? undefined : Held.encode(next);
        };
        const own = (entry: Held) => (payload: Uint8Array | undefined) => {
          if (payload !== undefined)
            throw new Finding(`arena already holds ${idText(operation.id)}`);
          return Held.encode([entry]);
        };
        switch (operation.type) {
          case "cellAssign":
            step(Key.cell(operation.containerId), live(true), {
              kind: "cell",
              container: operation.containerId,
            });
            break;
          case "mapAssign":
          case "mapRetract":
            step(
              Key.map(operation.containerId, operation.key),
              live(operation.type === "mapAssign"),
              { kind: "map", container: operation.containerId, name: operation.key },
            );
            break;
          case "setAdd":
          case "setRetract":
            step(
              Key.set(operation.containerId, operation.value),
              live(operation.type === "setAdd"),
              {
                kind: "set",
                container: operation.containerId,
              },
            );
            break;
          case "countAdd":
            step(
              Key.count(operation.containerId),
              (payload) => {
                const sum = Arena.count(payload) + operation.delta;
                return sum === 0n ? undefined : Arena.sum(sum);
              },
              { kind: "count", container: operation.containerId },
            );
            break;
          case "treeInsert":
          case "treeMove":
          case "treeRetract":
            // A tree is held to every node it was ever given: a bound, measured past it.
            if (operation.type === "treeInsert")
              tally(operation.containerId, 0, 1, Measure.node(operation.value));
            step(Key.tree(operation.containerId, operation.id), own(held));
            break;
          case "textMarkAssign":
          case "textMarkRetract":
            marks.set(operation.id, { operation, held, knows });
            break;
          default:
            step(Key.operation(operation.id), own(held));
        }
        if (Order.ordering(operation) && "containerId" in operation)
          ordered.set(
            operation.containerId,
            (ordered.get(operation.containerId) ?? false) || operation.type.startsWith("sequence"),
          );
      }
    }
    const lookup = new Lookup(root, read.values);
    await lookup.load([
      ...[...steps.keys()].filter((key) => Key.tag(key) !== TAG.piece),
      ...placed.flatMap(({ frame }) => frame.group.operations.flatMap(Order.reads)),
    ]);
    const order = new Order(lookup, read.order);
    // A context names its actors' latest groups, so it holds as many groups as its leaves and their
    // counters sum to; holding as many as were placed before it, it holds every one of them.
    let count = BigInt(before);
    try {
      for (const { frame, height, context } of placed) {
        const before = count;
        count += 1n;
        for (const operation of frame.group.operations) {
          if (Order.ordering(operation)) await order.apply(operation, height);
          const mark = marks.get(operation.id);
          if (mark === undefined) continue;
          const trie = context.trie();
          const whole = BigInt(trie.size) + trie.total === before;
          const window = await Window.freeze(
            order,
            mark.operation.containerId,
            mark.operation.scalarIds,
            mark.operation.affinity,
            mark.knows,
            whole,
          );
          await order.place(
            mark.operation.containerId,
            mark.operation.id,
            window,
            mark.operation.scalarIds,
          );
          const { held } = mark;
          const frozen = new Held(
            held.height,
            held.id,
            held.bytes,
            held.pieces,
            undefined,
            window.encode(),
          );
          step(Key.mark(mark.operation.containerId, mark.operation.id), (payload) => {
            if (payload !== undefined)
              throw new Finding(`arena already holds ${idText(mark.operation.id)}`);
            return Held.encode([frozen]);
          });
        }
      }
    } catch (error) {
      if (error instanceof Unindexable)
        throw hostedError("EMBEDDED_INVARIANT", `The arena cannot place ${error.message}.`);
      throw error;
    }
    const sizes = new Map<string, Tally>();
    if (counting)
      for (const [container, sequence] of ordered) {
        const { items, bytes } = await order.size(container);
        sizes.set(container, { keys: 0, items: sequence ? items : 0, bytes });
      }
    const { pages, entries, places } = await order.flush();
    for (const [id, place] of places) {
      step(Key.operation(id), (payload) => {
        if (payload === undefined) throw new Finding(`arena holds no ${idText(id)} to place`);
        return Held.encode(
          Held.decode(payload).map((held) => (held.id === id ? held.at(place) : held)),
        );
      });
    }
    // Each slot is read and changed here, so a contribution a slot drops takes the pieces its
    // bytes are kept in with it.
    const changes = new Map<string, Apply>();
    const tallied: [Slot, Uint8Array | undefined, Uint8Array | undefined][] = [];
    for (const [key, applied] of steps) {
      const tag = Key.tag(key);
      const before = tag === TAG.piece ? undefined : await lookup.get(key);
      const after = applied.reduce<Uint8Array | undefined>(
        (current, apply) => apply(current),
        before,
      );
      changes.set(key, () => after);
      const slot = slots.get(key);
      if (counting && slot !== undefined) tallied.push([slot, before, after]);
      if (before === undefined || tag === TAG.count) continue;
      const kept = new Set(after === undefined ? [] : Held.decode(after).map(({ id }) => id));
      for (const dropped of Held.decode(before)) {
        if (kept.has(dropped.id)) continue;
        for (const key of dropped.kept) changes.set(key, () => undefined);
      }
    }
    for (const [key, value] of entries) changes.set(key, () => value);
    // A contribution this slice keeps is read as it writes it, one it drops as the index held it.
    const now = async (key: string) => changes.get(key)?.(undefined) ?? (await lookup.get(key));
    const then = (key: string) => lookup.get(key);
    for (const [slot, before, after] of tallied)
      await Arena.#tally(
        slot,
        { payload: before, read: then },
        { payload: after, read: now },
        tally,
      );
    const update = await Tree.update(root, changes, read.values, lookup.pages);
    if (wanted.size > 0) throw new MissingNode([...wanted]);
    return {
      update,
      order: pages,
      ...(counting ? { tallies: { deltas, sizes } } : {}),
    };
  }

  /** A stored root as the arena reads it. */
  static root(this: void, stored: StoredRoot): ArenaRoot {
    return {
      values: unbuffer(stored.values),
      causal: unbuffer(stored.causal),
      count: stored.count,
    };
  }

  /** A root as a checkpoint or a `roots` row stores it. */
  static stored(this: void, root: ArenaRoot): StoredRoot {
    return { values: buffer(root.values), causal: buffer(root.causal), count: root.count };
  }

  /**
   * A count's sum as its entry and the image spell it: a descriptor byte of sign and length, then
   * the magnitude's big-endian bytes with no leading zero. No decimal text is kept inside.
   */
  static count(this: void, payload: Uint8Array | undefined): bigint {
    if (payload === undefined) return 0n;
    const descriptor = payload[0] ?? 0;
    const length = descriptor & 0x7f;
    if (length === 0 || payload.length !== length + 1 || payload[1] === 0)
      throw new Finding("arena count is malformed");
    let magnitude = 0n;
    for (const byte of payload.subarray(1)) magnitude = (magnitude << 8n) | BigInt(byte);
    return (descriptor & 0x80) === 0 ? magnitude : -magnitude;
  }

  /** A nonzero sum as [`Arena.count`] reads it. */
  static sum(this: void, sum: bigint): Uint8Array {
    let magnitude = sum < 0n ? -sum : sum;
    const bytes: number[] = [];
    for (; magnitude > 0n; magnitude >>= 8n) bytes.push(Number(magnitude & 0xffn));
    if (bytes.length > 0x7f) throw new Finding("arena count is past what a descriptor spells");
    bytes.push((sum < 0n ? 0x80 : 0x00) | bytes.length);
    return Uint8Array.from(bytes.reverse());
  }

  /**
   * What a slot's change from `before` to `after` moves its container's tally by: a map key's
   * presence and its rendered entry, a cell's rendered value, a set member's presence, a count's
   * digits. A slot renders its highest-priority live contribution, read whole with `read`.
   */
  static async #tally(
    { kind, container, name }: Slot,
    was: Slotted,
    is: Slotted,
    tally: (container: string, keys: number, items: number, bytes: number) => void,
  ): Promise<void> {
    const live = ({ payload }: Slotted) => (payload === undefined ? 0 : 1);
    const rendered = async ({ payload, read }: Slotted) => {
      if (payload === undefined) return undefined;
      let best: Held | undefined;
      for (const held of Held.decode(payload))
        if (best === undefined || comparePriority(Arena.#priority(held), Arena.#priority(best)) > 0)
          best = held;
      if (best === undefined) return undefined;
      const authored = (await best.whole(read)).operation;
      return { id: best.id, value: "value" in authored ? scalar(authored.value) : undefined };
    };
    switch (kind) {
      case "map":
      case "cell": {
        const [from, to] = await Promise.all([rendered(was), rendered(is)]);
        if (from?.id === to?.id) return;
        const bytes = (held: typeof from) =>
          held?.value === undefined
            ? 0
            : name !== undefined
              ? Measure.entry(name, held.value)
              : Measure.scalar(held.value);
        tally(container, kind === "map" ? live(is) - live(was) : 0, 0, bytes(to) - bytes(from));
        return;
      }
      case "set": {
        const items = live(is) - live(was);
        if (items === 0) return;
        const member = await rendered(items > 0 ? is : was);
        tally(
          container,
          0,
          items,
          member?.value === undefined ? 0 : items * Measure.item(member.value),
        );
        return;
      }
      case "count": {
        // A count renders as its decimal digits.
        const digits = ({ payload }: Slotted) => `${Arena.count(payload)}`.length;
        tally(container, 0, 0, digits(is) - digits(was));
        return;
      }
    }
  }

  /** A held operation's priority: the height its group was placed at, and its identity. */
  static #priority(this: void, held: Held): Priority {
    const { actor, counter, ordinal } = identity(held.id);
    return [held.height, actor, counter, BigInt(ordinal)];
  }

  /**
   * The live pages of one tree in `span`. Spans come only from the tree's own reads: a fold's
   * `Tree.ranges`, at most `RANGES` a round over the pages its changes reach, and a scan of one
   * container's scope, which the projection bounds (`fits`) bound. A page is a leaf of at most
   * `LEAF_BYTES` or a node of at most `2 ** STRIDE` entries, so a push's read is bounded by what
   * its witness (at most 1,024 changes) touches, never by what the application stored.
   */
  #range(fieldId: Id<"fields">, tree: ArenaTree, span?: readonly [string, string]) {
    return this.ctx.db
      .query("arenaPages")
      .withIndex("by_fieldid_and_tree_and_until_and_position", (q) => {
        const range = q.eq("fieldId", fieldId).eq("tree", tree).eq("until", undefined);
        return span === undefined
          ? range
          : range.gte("position", buffer(span[0])).lte("position", buffer(span[1]));
      });
  }

  /**
   * Reads of one tree as it stood at `cursor`: the root recorded there. A page live then is either
   * live still and written at or before it, or superseded after it; the versions superseded after
   * it are the churn since, read once, so a read costs what a live read does and what changed
   * since `cursor`, never the history before it.
   */
  at(fieldId: Id<"fields">, tree: ArenaTree, cursor: bigint): TreeRead {
    let churn: Promise<[string, ArrayBuffer][]> | undefined;
    const since = async () => {
      const pages = new Map<string, ArrayBuffer>();
      for await (const page of this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_tree_and_until_and_position", (q) =>
          q.eq("fieldId", fieldId).eq("tree", tree).gt("until", cursor),
        )) {
        if (Arena.#cursor(page.since) <= cursor) pages.set(unbuffer(page.position), page.bytes);
      }
      return Arena.#sorted(pages);
    };
    return async (ranges) => {
      churn ??= since();
      const changed = await churn;
      const pages = new Map<string, ArrayBuffer>();
      for (const span of ranges) {
        for (const page of await this.#range(fieldId, tree, span).collect()) {
          if (Arena.#cursor(page.since) <= cursor) pages.set(unbuffer(page.position), page.bytes);
        }
        for (const [position, bytes] of Arena.#within(changed, span)) pages.set(position, bytes);
      }
      return pages;
    };
  }

  /**
   * Point reads of one tree as it stood at `cursor`: each page the version written at or before it
   * and superseded after it, if any. A page costs one index range whatever was written since, so a
   * pass reading a pinned root a slice at a time costs its slice, never the churn since `cursor`.
   */
  pinned(fieldId: Id<"fields">, tree: ArenaTree, cursor: bigint): TreeRead {
    return async (ranges) => {
      const pages = new Map<string, ArrayBuffer>();
      for (const [position, last] of ranges) {
        if (position !== last)
          throw hostedError("EMBEDDED_INVARIANT", "A pinned arena read names one page at a time.");
        for await (const version of this.ctx.db
          .query("arenaPages")
          .withIndex("by_fieldid_and_tree_and_position_and_since", (q) =>
            q
              .eq("fieldId", fieldId)
              .eq("tree", tree)
              .eq("position", buffer(position))
              .lte("since", cursor),
          )
          .order("desc")) {
          const until = version.until === undefined ? undefined : Arena.#cursor(version.until);
          if (until === undefined || until > cursor) {
            pages.set(position, version.bytes);
            break;
          }
          // Versions of one page never overlap, so one gone before `cursor` ends the search; one
          // written and superseded within the commit at `cursor` stands beside the version kept.
          if (Arena.#cursor(version.since) < cursor) break;
        }
      }
      return pages;
    };
  }

  /** `pages` in position order, so a range among them is one seek and the pages it holds. */
  static #sorted(this: void, pages: ReadonlyMap<string, ArrayBuffer>): [string, ArrayBuffer][] {
    return [...pages].toSorted(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0));
  }

  /** The pages of `sorted` (in position order) within the inclusive `[from, to]`. */
  static *#within(
    this: void,
    sorted: readonly [string, ArrayBuffer][],
    [from, to]: readonly [string, string],
  ): Generator<[string, ArrayBuffer]> {
    let low = 0;
    let high = sorted.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((sorted[middle]?.[0] ?? to) < from) low = middle + 1;
      else high = middle;
    }
    for (let at = low; at < sorted.length; at += 1) {
      const page = sorted[at];
      if (page === undefined || page[0] > to) return;
      yield page;
    }
  }

  /** A page version's cursor, which a later transaction always reads committed. */
  static #cursor(this: void, cursor: Doc<"arenaPages">["since"]): bigint {
    if (typeof cursor === "bigint") return cursor;
    throw hostedError("EMBEDDED_INVARIANT", "An arena page is read inside the fold that wrote it.");
  }

  /** Reads of one tree's pages. */
  read(fieldId: Id<"fields">, tree: ArenaTree): TreeRead {
    return this.#reader(fieldId, tree, new Map());
  }

  /** Point reads of the values tree `root` names, as it stood at `cursor` when given. */
  lookup(fieldId: Id<"fields">, root: string, cursor?: bigint): Lookup {
    return new Lookup(
      root,
      cursor === undefined
        ? this.#reader(fieldId, "values", new Map())
        : this.at(fieldId, "values", cursor),
    );
  }

  /** The field's order index, read through `values`, as it stood at `cursor` when given. */
  order(fieldId: Id<"fields">, values: Lookup, cursor?: bigint): Order {
    return new Order(
      values,
      cursor === undefined
        ? this.#reader(fieldId, "order", new Map())
        : this.at(fieldId, "order", cursor),
    );
  }

  /** A reader of one tree's leaves that remembers the row of every leaf it read. */
  #reader(fieldId: Id<"fields">, tree: ArenaTree, rows: Map<string, Id<"arenaPages">>): TreeRead {
    return async (ranges) => {
      const pages = new Map<string, ArrayBuffer>();
      for (const span of ranges) {
        let held = this.live.held(fieldId, tree, span);
        if (held === undefined) {
          held = (await this.#range(fieldId, tree, span).collect()).map(
            (page): [string, LivePage] => [
              unbuffer(page.position),
              { bytes: page.bytes, id: page._id },
            ],
          );
          this.live.read(fieldId, tree, span, held);
        }
        for (const [position, page] of held) {
          pages.set(position, page.bytes);
          rows.set(position, page.id);
        }
      }
      return pages;
    };
  }

  /**
   * What `placed` (in delivery order) adds to the values index `root` names, read through `read`,
   * with its order pages. Throws a {@link Finding} when the trees disagree with the root.
   */
  static async step(
    this: void,
    stood: { readonly values: string; readonly count: number },
    placed: readonly Placement[],
    read: { readonly values: TreeRead; readonly order: TreeRead },
    nodes: Nodes,
    counting = false,
  ): Promise<ArenaValues> {
    // A settle round that met a context node it had not loaded runs again from the start: it
    // asks for the pages the last round read, which it reads once.
    const remembered = {
      values: Arena.#remembered(read.values),
      order: Arena.#remembered(read.order),
    };
    return await nodes.settle(
      async () => await Arena.values(stood.values, placed, remembered, stood.count, counting),
    );
  }

  /** `read`, answering a range it already read from what it read then. */
  static #remembered(this: void, read: TreeRead): TreeRead {
    const held = new Map<string, ReadonlyMap<string, ArrayBuffer>>();
    return async (ranges) => {
      const key = ([from, to]: readonly [string, string]) => `${from}\0${to}`;
      const missing = ranges.filter((range) => !held.has(key(range)));
      const fresh = Arena.#sorted(missing.length === 0 ? new Map() : await read(missing));
      for (const range of missing) held.set(key(range), new Map(Arena.#within(fresh, range)));
      const pages = new Map<string, ArrayBuffer>();
      for (const range of ranges)
        for (const [position, bytes] of held.get(key(range)) ?? []) pages.set(position, bytes);
      return pages;
    };
  }

  /**
   * The arena a fold publishes beside its checkpoint: the one `checkpoint` names (none before the
   * field's first fold) with the frames the push placed applied at their placements, and the fold's
   * own clock as its causal page. An arena that disagrees with
   * itself is a broken invariant: nothing rebuilds it, since nothing else holds the field's state.
   */
  async fold(
    field: Doc<"fields">,
    checkpoint: Doc<"checkpoints"> | undefined,
    appended: readonly Frame[],
    clock: ArrayBuffer,
    given?: Pick<Tail, "heights" | "contexts">,
  ): Promise<ArenaFold> {
    const stood = checkpoint === undefined ? undefined : Arena.root(checkpoint.arena);
    try {
      const nodes = new Nodes(this.ctx, field, new Paths());
      const placements = await this.placements(field, appended, nodes, given);
      const [causalRow] = await this.#range(field._id, "root", ["causal", "causal"]).take(1);
      const rows = {
        values: new Map<string, Id<"arenaPages">>(),
        order: new Map<string, Id<"arenaPages">>(),
      };
      const values = await Arena.step(
        { values: stood?.values ?? Tree.empty, count: stood?.count ?? 0 },
        placements,
        {
          values: this.#reader(field._id, "values", rows.values),
          order: this.#reader(field._id, "order", rows.order),
        },
        nodes,
        true,
      );
      const pages: ArenaPage[] = [];
      const removed: ArenaFold["removed"] = [];
      const page = (tree: ArenaTree, position: string, bytes: Uint8Array | ArrayBuffer) => {
        const id = (tree === "root" ? causalRow?._id : rows[tree].get(position)) ?? undefined;
        pages.push({
          tree,
          position,
          bytes: bytes instanceof Uint8Array ? bytes.slice().buffer : bytes,
          ...(id === undefined ? {} : { id }),
        });
      };
      for (const [position, bytes] of values.update.written) page("values", position, bytes);
      for (const position of values.update.removed) {
        const id = rows.values.get(position);
        if (id === undefined) throw new Finding(`arena page ${position} is missing`);
        removed.push({ tree: "values", position, id });
      }
      for (const [position, bytes] of values.order) page("order", position, bytes);
      const causal = Arena.causal(clock);
      page("root", "causal", causal.bytes);
      return {
        root: {
          values: values.update.root,
          causal: causal.digest,
          count: (stood?.count ?? 0) + placements.length,
        },
        tallies: values.tallies ?? { deltas: new Map(), sizes: new Map() },
        pages,
        removed,
      };
    } catch (error) {
      if (error instanceof Finding)
        throw hostedError("EMBEDDED_INVARIANT", `merge arena finding: ${error.message}`);
      throw error;
    }
  }

  /**
   * Publish a fold's arena: each page it writes as a new version, superseding the one it read. No
   * version is rewritten, so every retained root still reads as it did.
   */
  async write(
    this: Arena<MutationCtx>,
    field: Doc<"fields">,
    arena: ArenaFold,
  ): Promise<ArenaRoot> {
    const now = this.ctx.db.vars.commitTs;
    for (const { tree, position, id } of arena.removed) {
      await this.ctx.db.patch("arenaPages", id, { until: now });
      this.live.write(field._id, tree, position, undefined);
    }
    for (const page of arena.pages) {
      if (page.id !== undefined) await this.ctx.db.patch("arenaPages", page.id, { until: now });
      const id = await this.ctx.db.insert("arenaPages", {
        fieldId: field._id,
        tree: page.tree,
        position: buffer(page.position),
        bytes: page.bytes,
        since: now,
      });
      this.live.write(field._id, page.tree, page.position, { bytes: page.bytes, id });
    }
    return arena.root;
  }
}
