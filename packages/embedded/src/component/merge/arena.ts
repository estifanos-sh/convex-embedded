import {
  type Clock,
  ClockTrie,
  Context,
  MissingNode,
  Paths,
  resolveWitness,
} from "../../merge/clock";
import type { Tail } from "./field";
import { Unanswerable } from "./history";
import { Rows } from "./rows";
import { Nodes } from "./nodes";
import { hex, unhex } from "../../merge/identity";
import type { Operation } from "../../merge/model";
import { encodeAuthored } from "../../merge/operation";
import { record } from "../../lib/record";
import { scalarKey } from "../../merge/state";
import { Frame, ROOT, operationText } from "../../merge/frame";
import { Finding, Tree, type TreeRead, type TreeUpdate } from "./tree";
import { Held } from "./held";
import { Lookup } from "./lookup";
import { Window } from "./marks";
import { Order, Unindexable } from "./order";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { hostedError } from "../../lib/error";
import { inadmissible } from "../../merge/inadmissible";

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** One clock leaf as the clock stores it: three strings, or `undefined`. */
const leaf = (value: unknown): readonly [string, string, string] | undefined => {
  if (!Array.isArray(value) || value.length !== 3) return undefined;
  const [actor, counter, digest]: unknown[] = value;
  return typeof actor === "string" && typeof counter === "string" && typeof digest === "string"
    ? [actor, counter, digest]
    : undefined;
};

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

export type ArenaTree = "values" | "order" | "root";

/** The values index after a slice, and the order pages it writes beside it. */
export interface ArenaValues {
  readonly update: TreeUpdate;
  readonly order: ReadonlyMap<string, Uint8Array>;
  /** The scalars the order walked one by one, which a scaling gate counts. */
  readonly walked: number;
}

export interface ArenaPage {
  readonly tree: ArenaTree;
  readonly position: string;
  readonly bytes: ArrayBuffer;
  /** The row the fold read at this position, replaced in place; absent for a new position. */
  readonly id?: Id<"arenaPages">;
}

/** A fold's arena: the root it publishes and the pages it writes. */
export interface ArenaFold {
  readonly root: ArenaRoot;
  readonly pages: ArenaPage[];
  readonly removed: Id<"arenaPages">[];
}

const DIGITS = /^(0|[1-9][0-9]*)$/;

/** `actor:counter:ordinal`, as the identity of the group it belongs to and its place there. */
const identity = (id: string) => {
  const [actor = "", counter = "", ordinal = ""] = id.split(":");
  if (!/^[0-9a-f]{32}$/.test(actor) || !DIGITS.test(counter) || !DIGITS.test(ordinal)) {
    throw new Finding(`arena operation ${id} is malformed`);
  }
  return {
    group: `${actor}:${counter}`,
    actor,
    counter: BigInt(counter),
    ordinal: Number(ordinal),
  };
};

/**
 * The materialized state of one field (C2): what every read, replay and image answers from. Each
 * fold applies its slice of the tail to it, so it is never rebuilt from history. Each tree is a
 * {@link Tree}: pages keyed by position whose shape is a function of the set of entries alone, so
 * every delivery order and fold cadence of one history publishes the same root. Pages are rows
 * keyed by position, so a fold reads its touched pages in a few ranges and rewrites them in place.
 */
/** What one order unit spends of a fold's budget, beside its operation's own entry. */
const ORDER_UNIT = 2;

export class Arena<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /**
   * The placement `frame` would take on the field, unplaced: its witness rebuilt against the rows
   * of the groups it names. Refuses it, typed, when its witness does not resolve there.
   */
  async resolved(
    field: Doc<"fields">,
    frame: Frame,
  ): Promise<{ readonly height: bigint; readonly context: Context }> {
    const rows = await Rows.open(this.ctx, field, hex(frame.lineage), [frame]);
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
   * The tail frames `frame`'s author had seen, when its context holds the cut the field's
   * checkpoint `folded` stands at: the cut its group was authored from is then that state and
   * those frames. `undefined` when the context predates the checkpoint, whose state no longer
   * holds the history that cut would read. Refuses the frame, typed, when it does not resolve on
   * the field.
   */
  async seen(
    field: Doc<"fields">,
    frame: Frame,
    folded: Clock,
    frames: readonly Frame[],
  ): Promise<readonly Frame[] | undefined> {
    const rows = await Rows.open(this.ctx, field, hex(frame.lineage), [frame]);
    try {
      return await rows.nodes.run(() => {
        const resolved = resolveWitness(
          frame.witness,
          { lineage: frame.lineage },
          frame.root,
          (id) => rows.height(id),
          (id) => rows.cut(id),
          rows.paths,
        );
        if ("refused" in resolved) throw inadmissible(resolved.refused);
        const trie = resolved.context.trie();
        if (!folded.context.trie().within(trie)) return undefined;
        return frames.filter(({ actor, counter }) => (trie.get(actor)?.counter ?? -1n) >= counter);
      });
    } catch (error) {
      if (error instanceof Unanswerable) throw Arena.#unanswerable(frame);
      throw error;
    }
  }

  /** The rows of the groups a frame names cannot answer: every placed group's row carries them. */
  static #unanswerable(frame: Frame) {
    return hostedError(
      "EMBEDDED_INVARIANT",
      `The rows of the groups ${frame.group.id} names cannot resolve it.`,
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
    given?: Pick<Tail, "heights" | "contexts" | "roots">,
  ): Promise<{ readonly frame: Frame; readonly height: bigint; readonly context: Context }[]> {
    const contexts = new Map<string, Context>();
    const placed = [];
    for (const frame of frames) {
      const carried = given?.contexts?.get(frame.group.id);
      const height = given?.heights.get(frame.group.id);
      if (carried !== undefined && height !== undefined) {
        placed.push({ frame, height, context: carried });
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
              q.eq("fieldId", field._id).eq("groupId", frame.group.id),
            )
            .unique()
        )?.height;
      if (placedAt === undefined)
        throw new Finding(`arena frame ${frame.group.id} has no group row`);
      let context = contexts.get(frame.root);
      if (context === undefined) {
        const trie =
          given?.roots?.get(frame.root) ??
          (
            await this.ctx.db
              .query("contexts")
              .withIndex("by_fieldid_and_root", (q) =>
                q.eq("fieldId", field._id).eq("root", frame.root),
              )
              .unique()
          )?.trie;
        if (trie === undefined) throw new Finding(`arena frame ${frame.group.id} has no context`);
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

  /**
   * What folding a frame spends of a fold's budget: its operations, the order units its ordering
   * operations and marks reach, and the frame itself. A unit weighs `ORDER_UNIT`: it reads an
   * order leaf and its path and the values entries that place what it anchors on and what a split
   * moves, each spread across both trees however much history the field holds.
   */
  static weight(this: void, frame: Frame): number {
    return (
      frame.group.operations.reduce(
        (total, operation) =>
          total +
          1 +
          (Order.ordering(operation) ||
          operation.type === "textMarkAssign" ||
          operation.type === "textMarkRetract"
            ? ORDER_UNIT * Order.work(operation)
            : 0),
        0,
      ) + 1
    );
  }

  /**
   * What a frame's operations ask of the arena's order beyond one entry each: the scalars its text
   * retractions and marks name, and the runs its insertions place.
   */
  static work(this: void, frame: Frame): number {
    return frame.group.operations.reduce((total, operation) => total + Order.work(operation), 0);
  }

  /** The causal page: the clock's leaves in actor order beside the root they digest to. */
  static causal(clock: ArrayBuffer): { digest: string; bytes: ArrayBuffer } {
    const parsed = record(JSON.parse(decoder.decode(clock)));
    const root = parsed?.root;
    const stored: unknown[] | undefined = Array.isArray(parsed?.leaves) ? parsed.leaves : undefined;
    const leaves = (stored ?? []).map(leaf).filter((each) => each !== undefined);
    if (typeof root !== "string" || stored === undefined || leaves.length !== stored.length) {
      throw hostedError("EMBEDDED_INVARIANT", "A stored clock is not a root and its leaves.");
    }
    const bytes = encoder.encode(
      JSON.stringify([root, leaves.toSorted(([left], [right]) => (left < right ? -1 : 1))]),
    );
    return { digest: Tree.digest(bytes), bytes: bytes.slice().buffer };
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
  ): Promise<ArenaValues> {
    const steps = new Map<string, ((held: string | undefined) => string | undefined)[]>();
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
    const step = (
      slot: readonly string[],
      apply: (held: string | undefined) => string | undefined,
    ) => {
      const key = JSON.stringify(slot);
      steps.set(key, [...(steps.get(key) ?? []), apply]);
    };
    for (const { frame, height, context } of placed) {
      const { group } = frame;
      // A context is read back as far as it is walked: a branch not loaded yet is named, and the
      // caller loads what this pass named and asks again.
      const seen = {
        get: (actor: string) => {
          try {
            return context.trie().get(unhex(actor))?.counter;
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
        const { inline: bytes, pieces } = Held.pieces(operation.id, hex(encodeAuthored(authored)));
        for (const [key, piece] of pieces) steps.set(key, [() => piece]);
        const held = new Held(height, operation.id, bytes);
        // What this operation's author saw: its group's earlier operations and its context.
        const knows = (id: string) => {
          const { group: owner, actor, counter, ordinal: at } = identity(id);
          return (owner === group.id && at < ordinal) || (seen.get(actor) ?? -1n) >= counter;
        };
        const saw = (other: Held) => knows(other.id);
        const live = (keep: boolean) => (payload: string | undefined) => {
          const next = (payload === undefined ? [] : Held.decode(payload)).filter(
            (other) => !saw(other),
          );
          if (keep) next.push(held);
          return next.length === 0 ? undefined : Held.encode(next);
        };
        const own = (entry: Held) => (payload: string | undefined) => {
          if (payload !== undefined) throw new Finding(`arena already holds ${operation.id}`);
          return Held.encode([entry]);
        };
        switch (operation.type) {
          case "cellAssign":
            step(["cell", operation.containerId], live(true));
            break;
          case "mapAssign":
          case "mapRetract":
            step(
              ["map", operation.containerId, operation.key],
              live(operation.type === "mapAssign"),
            );
            break;
          case "setAdd":
          case "setRetract":
            step(
              ["set", operation.containerId, scalarKey(operation.value)],
              live(operation.type === "setAdd"),
            );
            break;
          case "countAdd":
            step(["count", operation.containerId], (payload) => {
              if (payload !== undefined && !/^-?(0|[1-9][0-9]*)$/.test(payload)) {
                throw new Finding("arena count is malformed");
              }
              const sum = BigInt(payload ?? "0") + BigInt(operation.delta);
              return sum === 0n ? undefined : `${sum}`;
            });
            break;
          case "treeInsert":
          case "treeMove":
          case "treeRetract":
            step(["tree", operation.containerId, operation.id], own(held));
            break;
          case "textMarkAssign":
          case "textMarkRetract":
            marks.set(operation.id, {
              operation,
              held: new Held(height, operation.id, bytes),
              knows,
            });
            break;
          default:
            step(["operation", operation.id], own(held));
        }
      }
    }
    const lookup = new Lookup(root, read.values);
    await lookup.load([
      ...[...steps.keys()].filter((slot) => !slot.startsWith('["bytes"')),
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
          const frozen = new Held(held.height, held.id, held.bytes, undefined, window.encode());
          step(["mark", mark.operation.containerId, mark.operation.id], (payload) => {
            if (payload !== undefined)
              throw new Finding(`arena already holds ${mark.operation.id}`);
            return Held.encode([frozen]);
          });
        }
      }
    } catch (error) {
      if (error instanceof Unindexable)
        throw hostedError("EMBEDDED_INVARIANT", `The arena cannot place ${error.message}.`);
      throw error;
    }
    const { pages, entries, places, walked } = await order.flush();
    for (const [id, place] of places) {
      step(["operation", id], (payload) => {
        if (payload === undefined) throw new Finding(`arena holds no ${id} to place`);
        return Held.encode(
          Held.decode(payload).map((held) => (held.id === id ? held.at(place) : held)),
        );
      });
    }
    // Each slot is read and changed here, so a contribution a slot drops takes the pieces its
    // bytes are kept in with it.
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const [slot, applied] of steps) {
      const before = slot.startsWith('["bytes"') ? undefined : await lookup.get(slot);
      const after = applied.reduce<string | undefined>((current, apply) => apply(current), before);
      changes.set(slot, () => after);
      if (before === undefined || slot.startsWith('["count"')) continue;
      const kept = new Set(after === undefined ? [] : Held.decode(after).map(({ id }) => id));
      for (const dropped of Held.decode(before)) {
        if (kept.has(dropped.id)) continue;
        for (const key of dropped.kept) changes.set(key, () => undefined);
      }
    }
    for (const [key, value] of entries) changes.set(key, () => value);
    const update = await Tree.update(root, changes, read.values, lookup.pages);
    if (wanted.size > 0) throw new MissingNode([...wanted]);
    return { update, order: pages, walked };
  }

  #range(fieldId: Id<"fields">, tree: ArenaTree, span?: readonly [string, string]) {
    return this.ctx.db
      .query("arenaPages")
      .withIndex("by_fieldid_and_tree_and_until_and_position", (q) => {
        const range = q.eq("fieldId", fieldId).eq("tree", tree).eq("until", undefined);
        return span === undefined ? range : range.gte("position", span[0]).lte("position", span[1]);
      });
  }

  /**
   * Reads of one tree as it stood at `cursor`: the root recorded there. A page live then is either
   * live still and written at or before it, or superseded after it; the versions superseded after
   * it are the churn since, read once, so a read costs what a live read does and what changed
   * since `cursor`, never the history before it.
   */
  at(fieldId: Id<"fields">, tree: ArenaTree, cursor: bigint): TreeRead {
    let churn: Promise<Map<string, ArrayBuffer>> | undefined;
    const since = async () => {
      const pages = new Map<string, ArrayBuffer>();
      for await (const page of this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_tree_and_until_and_position", (q) =>
          q.eq("fieldId", fieldId).eq("tree", tree).gt("until", cursor),
        )) {
        if (Arena.#cursor(page.since) <= cursor) pages.set(page.position, page.bytes);
      }
      return pages;
    };
    return async (ranges) => {
      churn ??= since();
      const changed = await churn;
      const pages = new Map<string, ArrayBuffer>();
      for (const span of ranges) {
        for (const page of await this.#range(fieldId, tree, span).collect()) {
          if (Arena.#cursor(page.since) <= cursor) pages.set(page.position, page.bytes);
        }
        for (const [position, bytes] of changed) {
          if (position >= span[0] && position <= span[1]) pages.set(position, bytes);
        }
      }
      return pages;
    };
  }

  /** A page version's cursor, which a later transaction always reads committed. */
  static #cursor(this: void, cursor: Doc<"arenaPages">["since"]): bigint {
    if (typeof cursor === "bigint") return cursor;
    throw hostedError("EMBEDDED_INVARIANT", "An arena page is read inside the fold that wrote it.");
  }

  /** The container the operation `id` the values index holds belongs to, if it holds one. */
  static async container(this: void, lookup: Lookup, id: string): Promise<string | undefined> {
    const payload = await lookup.get(JSON.stringify(["operation", id]));
    const [kept] = payload === undefined ? [] : Held.decode(payload);
    const held = await kept?.whole((key) => lookup.get(key));
    if (held === undefined) return undefined;
    const { operation: authored } = held;
    if (!("address" in authored)) return undefined;
    return authored.address === null ? ROOT : operationText(authored.address);
  }

  /** Reads of one tree's pages. */
  read(fieldId: Id<"fields">, tree: ArenaTree): TreeRead {
    return this.#reader(fieldId, tree, new Map());
  }

  /** Point reads of the values tree `root` names. */
  lookup(fieldId: Id<"fields">, root: string): Lookup {
    return new Lookup(root, this.#reader(fieldId, "values", new Map()));
  }

  /** The field's order index, read through `values`, its values tree. */
  order(fieldId: Id<"fields">, values: Lookup): Order {
    return new Order(values, this.#reader(fieldId, "order", new Map()));
  }

  /** A reader of one tree's leaves that remembers the row of every leaf it read. */
  #reader(fieldId: Id<"fields">, tree: ArenaTree, rows: Map<string, Id<"arenaPages">>): TreeRead {
    return async (ranges) => {
      const pages = new Map<string, ArrayBuffer>();
      for (const span of ranges) {
        for (const page of await this.#range(fieldId, tree, span).collect()) {
          pages.set(page.position, page.bytes);
          rows.set(page.position, page._id);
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
  ): Promise<ArenaValues> {
    // A settle round that met a context node it had not loaded runs again from the start: it
    // asks for the pages the last round read, which it reads once.
    const remembered = {
      values: Arena.#remembered(read.values),
      order: Arena.#remembered(read.order),
    };
    return await nodes.settle(
      async () => await Arena.values(stood.values, placed, remembered, stood.count),
    );
  }

  /** `read`, answering a range it already read from what it read then. */
  static #remembered(this: void, read: TreeRead): TreeRead {
    const held = new Map<string, ReadonlyMap<string, ArrayBuffer>>();
    return async (ranges) => {
      const key = ([from, to]: readonly [string, string]) => `${from}\0${to}`;
      const missing = ranges.filter((range) => !held.has(key(range)));
      const fresh = missing.length === 0 ? new Map<string, ArrayBuffer>() : await read(missing);
      for (const range of missing) {
        const [from, to] = range;
        held.set(
          key(range),
          new Map([...fresh].filter(([position]) => position >= from && position <= to)),
        );
      }
      const pages = new Map<string, ArrayBuffer>();
      for (const range of ranges)
        for (const [position, bytes] of held.get(key(range)) ?? []) pages.set(position, bytes);
      return pages;
    };
  }

  /**
   * The arena a fold publishes beside its checkpoint: the one `checkpoint` names (none before the
   * field's first fold) with the tail applied, the tail's records checked against the heights the
   * push placed them at, and the fold's own clock as its causal page. An arena that disagrees with
   * itself is a broken invariant: nothing rebuilds it, since nothing else holds the field's state.
   */
  async fold(
    field: Doc<"fields">,
    checkpoint: Doc<"checkpoints"> | undefined,
    appended: readonly Frame[],
    placed: ReadonlyMap<string, bigint>,
    clock: ArrayBuffer,
  ): Promise<ArenaFold> {
    const stood = checkpoint?.arena;
    try {
      const nodes = new Nodes(this.ctx, field, new Paths());
      const placements = await this.placements(field, appended, nodes);
      for (const { frame, height } of placements) {
        if (placed.get(frame.group.id) !== height) {
          throw new Finding(`arena record ${frame.group.id} disagrees with its placement`);
        }
      }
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
      );
      const pages: ArenaPage[] = [];
      const removed: Id<"arenaPages">[] = [];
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
        removed.push(id);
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
    for (const id of arena.removed) await this.ctx.db.patch("arenaPages", id, { until: now });
    for (const page of arena.pages) {
      if (page.id !== undefined) await this.ctx.db.patch("arenaPages", page.id, { until: now });
      await this.ctx.db.insert("arenaPages", {
        fieldId: field._id,
        tree: page.tree,
        position: page.position,
        bytes: page.bytes,
        since: now,
      });
    }
    return arena.root;
  }
}
