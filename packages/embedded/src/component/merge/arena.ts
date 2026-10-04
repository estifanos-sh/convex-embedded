import type { internal } from "../_generated/api";
import { Reference } from "../../lib/reference";
import { sha256Digest } from "../../lib/sha";
import { Clock, ClockTrie, Context, MissingNode, Paths, resolveWitness } from "../../merge/clock";
import type { Tail } from "./field";
import { Unanswerable } from "./history";
import { Rows } from "./rows";
import { Nodes } from "./nodes";
import { ByteReader, vu32 } from "../../merge/bytes";
import { concat, hex, unhex } from "../../merge/identity";
import { Refusal } from "../../merge/refusal";
import type { ObservationTable } from "../../merge/materialize";
import type { ContainerKind, Operation } from "../../merge/model";
import { type AuthoredOperation, encodeAuthored } from "../../merge/operation";
import { record } from "../../lib/record";
import { State, scalarKey, type Observation } from "../../merge/state";
import { Frame, ROOT, operationText } from "../../merge/frame";
import { WIRE_BLOB_CHUNK_BYTES } from "../../contract/generated";
import { Blobs } from "../blob";
import { Finding, Tree, type TreeRead, type TreeUpdate } from "./tree";
import { Held } from "./held";
import { Lookup } from "./lookup";
import { Window } from "./marks";
import { Order, Unindexable } from "./order";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { hostedError } from "../../lib/error";

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs this module in the browser.
const ARENA_BUILD = Reference.make<typeof internal.protocol.arenaBuild>("protocol:arenaBuild");

const encoder = new TextEncoder();
const decoder = new TextDecoder();
/** The trees a filed page names, by the byte that spells each. */
const TREES: readonly ArenaTree[] = ["groups", "values", "order", "root"];

/** One clock leaf as the clock stores it: three strings, or `undefined`. */
const leaf = (value: unknown): readonly [string, string, string] | undefined => {
  if (!Array.isArray(value) || value.length !== 3) return undefined;
  const [actor, counter, digest]: unknown[] = value;
  return typeof actor === "string" && typeof counter === "string" && typeof digest === "string"
    ? [actor, counter, digest]
    : undefined;
};

/** One group as the arena indexes it: every field is a function of the group's frame alone. */
export interface ArenaRecord {
  readonly id: string;
  /** One past the greatest height the group's context leaves claim: where every replica places it. */
  readonly height: bigint;
  readonly root: string;
  readonly frame: string;
}

/** One frame placed: the height its witness resolved to and the context it rebuilt. */
export interface Placement {
  readonly frame: Frame;
  readonly height: bigint;
  readonly context: Context;
}

/** An arena folded in memory, before a build files it: its roots and every page it holds. */
export interface Fresh {
  readonly root: Omit<ArenaRoot, "build"> & { readonly values: string };
  readonly pages: readonly {
    readonly tree: ArenaTree;
    readonly position: string;
    readonly bytes: ArrayBuffer;
  }[];
  /** Reads of its values tree, which a state image is written from. */
  readonly values: TreeRead;
}

/** The roots a checkpoint names: its build, each tree's top node digest, and its group count. */
export interface ArenaRoot {
  readonly build: string;
  readonly groups: string;
  /** The values index; absent once a group carries what it does not keep. */
  readonly values?: string;
  readonly causal: string;
  readonly count: number;
}

export type ArenaTree = "groups" | "values" | "order" | "root";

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

/** A fold's arena: the root it publishes and the pages it writes, why it has none, or none due. */
export type ArenaFold =
  | {
      readonly root: ArenaRoot;
      readonly pages: ArenaPage[];
      readonly removed: Id<"arenaPages">[];
    }
  | { readonly finding: string }
  | { readonly absent: true };

type Stood = Doc<"checkpoints">["arena"];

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

/** Bytes of history one rebuild step reads: more than any one frame, so a step always advances. */
const BUILD_BYTES = 2 * 1024 * 1024;

/**
 * The materialized-state index of one field epoch (C2), derived from the history checkpoint that
 * names it, never read to serve and never authoritative. Each tree is a {@link Tree}: pages keyed by
 * position whose shape is a function of the set of entries alone, so every delivery order, fold
 * cadence and rebuild of one history publishes the same root. Pages are rows keyed by position, so
 * a fold reads its touched pages in a few ranges and rewrites them in place.
 */
export class Arena<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** A placed frame's record: its group at the height the field placed it at. */
  static record(this: void, frame: Frame, height: bigint): ArenaRecord {
    return {
      id: frame.group.id,
      height,
      root: frame.root,
      frame: hex(sha256Digest(frame.identity)),
    };
  }

  /**
   * The placement `frame` would take on the field, unplaced: its witness rebuilt against the rows
   * of the groups it names. Throws a {@link Finding} when it does not resolve there.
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
          { epoch: frame.epoch, lineage: frame.lineage },
          frame.root,
          (id) => rows.height(id),
          (id) => rows.cut(id),
          rows.paths,
        ),
      );
      if ("refused" in resolved) throw new Finding(`frame ${frame.group.id} ${resolved.refused}`);
      return resolved;
    } catch (error) {
      if (error instanceof Unanswerable) throw new Finding(`frame ${frame.group.id} unanswerable`);
      throw error;
    }
  }

  /**
   * The tail frames `frame`'s author had seen, when its context holds the cut the field's
   * checkpoint `folded` stands at: the cut its group was authored from is then that state and
   * those frames. `undefined` when the context predates the checkpoint, whose state no longer
   * holds the history that cut would read. Throws a {@link Finding} when the frame does not
   * resolve on the field.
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
          { epoch: frame.epoch, lineage: frame.lineage },
          frame.root,
          (id) => rows.height(id),
          (id) => rows.cut(id),
          rows.paths,
        );
        if ("refused" in resolved) throw new Finding(`frame ${frame.group.id} ${resolved.refused}`);
        const trie = resolved.context.trie();
        if (!folded.context.trie().within(trie)) return undefined;
        return frames.filter(({ actor, counter }) => (trie.get(actor)?.counter ?? -1n) >= counter);
      });
    } catch (error) {
      if (error instanceof Unanswerable) throw new Finding(`frame ${frame.group.id} unanswerable`);
      throw error;
    }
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
        placed.push({ frame, height, context: carried });
        continue;
      }
      // Only a contribution or a mark asks what its author saw; any other frame's placement is
      // its height alone, so a text typed a group a keystroke reads no context per keystroke.
      if (height !== undefined && !frame.group.operations.some(Arena.#knowing)) {
        placed.push({ frame, height, context: Context.unread });
        continue;
      }
      const row = await this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
          q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("groupId", frame.group.id),
        )
        .unique();
      if (row === null) throw new Finding(`arena frame ${frame.group.id} has no group row`);
      let context = contexts.get(frame.root);
      if (context === undefined) {
        const stored = await this.ctx.db
          .query("contexts")
          .withIndex("by_fieldid_and_epoch_and_root", (q) =>
            q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("root", frame.root),
          )
          .unique();
        if (stored === null) throw new Finding(`arena frame ${frame.group.id} has no context`);
        context = Context.of(ClockTrie.stored(new Uint8Array(stored.trie), nodes.paths));
        contexts.set(frame.root, context);
      }
      placed.push({ frame, height: row.height, context });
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

  /** What folding a frame spends of a fold's budget: its operations, and the frame itself. */
  static weight(this: void, frame: Frame): number {
    return frame.group.operations.length + 1;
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

  /** Whether two roots a checkpoint could name are the same arena. */
  static same(this: void, left: Stood, right: Stood): boolean {
    const spell = (stood: Stood) =>
      stood === undefined
        ? null
        : "finding" in stood
          ? [stood.finding]
          : [stood.build, stood.groups, stood.values ?? null, stood.causal, stood.count];
    return JSON.stringify(spell(left)) === JSON.stringify(spell(right));
  }

  /** The groups index after inserting `records`; a record it already holds is a finding. */
  static async insert(
    root: string,
    records: readonly ArenaRecord[],
    read: TreeRead,
  ): Promise<TreeUpdate> {
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const record of records) {
      if (changes.has(record.id)) throw new Finding(`arena already holds ${record.id}`);
      changes.set(record.id, (held) => {
        if (held !== undefined) throw new Finding(`arena already holds ${record.id}`);
        return JSON.stringify([record.height.toString(), record.root, record.frame]);
      });
    }
    return await Tree.update(root, changes, read);
  }

  /** Every record the groups index holds, read whole and checked. */
  static async records(root: string, read: TreeRead): Promise<ArenaRecord[]> {
    return (await Tree.entries(root, read)).map(([id, payload]) => {
      const parsed: unknown = JSON.parse(payload);
      const [height, digest, frame]: unknown[] = Array.isArray(parsed) ? parsed : [];
      if (
        typeof height !== "string" ||
        typeof digest !== "string" ||
        typeof frame !== "string" ||
        !/^(0|[1-9][0-9]*)$/.test(height)
      ) {
        throw new Finding("arena record is malformed");
      }
      return { id, height: BigInt(height), root: digest, frame };
    });
  }

  /**
   * The values index after the groups `placed` (in the order the field placed them, each with its
   * height) are applied: every cell, map key and set member keeps its live contributions — none a
   * retraction or a later contribution to the slot saw — every count its sum, every create and
   * ordered operation its own entry, and every sequence and text container its {@link Order}.
   * `undefined` when a group carries what the index does not keep: a visibility group, or an
   * ordering operation naming what its container's order does not hold.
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
  ): Promise<ArenaValues | undefined> {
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
              held: new Held(height, operation.id, bytes, frame.root),
              knows,
            });
            break;
          default:
            step(["operation", operation.id], own(held));
        }
      }
    }
    const lookup = new Lookup(root, read.values);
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
            held.context,
            undefined,
            window.encode(),
          );
          step(["mark", mark.operation.containerId, mark.operation.id], (payload) => {
            if (payload !== undefined)
              throw new Finding(`arena already holds ${mark.operation.id}`);
            return Held.encode([frozen]);
          });
        }
      }
    } catch (error) {
      if (error instanceof Unindexable) return undefined;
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

  /**
   * Every active container of a field whose root is a `kind`, as `State` materializes the
   * operations the values index holds, at the heights they were placed at; a count reads as its
   * sum. A mark's author saw every group the context its root names covers, which `contexts`
   * reads back.
   */
  static async observations(
    kind: ContainerKind,
    root: string,
    read: TreeRead,
    contexts: (root: string) => Context,
  ): Promise<ObservationTable> {
    const groups = new Map<
      string,
      {
        actor: string;
        counter: bigint;
        height: bigint;
        operations: [number, AuthoredOperation][];
        context?: Context;
      }
    >();
    const counts = new Map<string, string>();
    const entries = await Tree.entries(root, read);
    const pieces = new Map(entries);
    for (const [key, payload] of entries) {
      const slot: unknown = JSON.parse(key);
      const [tag, container]: unknown[] = Array.isArray(slot) ? slot : [];
      if (tag === "count" && typeof container === "string") {
        counts.set(container, payload);
        continue;
      }
      if (tag === "bytes" || (typeof tag === "string" && Order.tags.has(tag))) continue;
      for (const kept of Held.decode(payload)) {
        const held = await kept.whole(async (piece) => pieces.get(piece));
        const { group, actor, counter, ordinal } = identity(held.id);
        const entry = groups.get(group) ?? { actor, counter, height: held.height, operations: [] };
        if (entry.height !== held.height) {
          throw new Finding(`arena group ${group} holds two heights`);
        }
        entry.operations.push([ordinal, held.operation]);
        if (held.context !== undefined) entry.context = contexts(held.context);
        groups.set(group, entry);
      }
    }
    const known = (context: Context) => {
      const trie = context.trie();
      return [...groups].flatMap(([id, { actor, counter }]) =>
        (trie.get(unhex(actor))?.counter ?? -1n) >= counter ? [id] : [],
      );
    };
    const state = new State(
      {
        epoch: "0",
        containers: [{ id: ROOT, kind }],
        groups: [...groups].map(([id, entry]) => ({
          id,
          actorId: entry.actor,
          counter: `${entry.counter}`,
          epoch: "0",
          dependencyGroupIds: entry.context === undefined ? [] : known(entry.context),
          operations: Frame.readable(
            id,
            entry.operations.toSorted(([left], [right]) => left - right),
          ),
        })),
      },
      new Map([...groups].map(([id, { height }]) => [id, height])),
    );
    const table: Record<string, Observation> = {
      ...state.materialize([...groups.keys()]).table,
    };
    for (const [container, value] of counts) {
      if (table[container]?.kind === "count") table[container] = { kind: "count", value };
    }
    return table;
  }

  #range(fieldId: Id<"fields">, build: string, tree: ArenaTree, span?: readonly [string, string]) {
    return this.ctx.db
      .query("arenaPages")
      .withIndex("by_fieldid_and_build_and_tree_and_position", (q) => {
        const range = q.eq("fieldId", fieldId).eq("build", build).eq("tree", tree);
        return span === undefined ? range : range.gte("position", span[0]).lte("position", span[1]);
      });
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

  /** Reads of one tree's pages in `build`. */
  read(fieldId: Id<"fields">, build: string, tree: ArenaTree): TreeRead {
    return this.#reader(fieldId, build, tree, new Map());
  }

  /** Point reads of the values tree `root` names in `build`. */
  lookup(fieldId: Id<"fields">, build: string, root: string): Lookup {
    return new Lookup(root, this.#reader(fieldId, build, "values", new Map()));
  }

  /** The order index of `build`, read through `values`, its values tree. */
  order(fieldId: Id<"fields">, build: string, values: Lookup): Order {
    return new Order(values, this.#reader(fieldId, build, "order", new Map()));
  }

  /** A reader of one tree's leaves that remembers the row of every leaf it read. */
  #reader(
    fieldId: Id<"fields">,
    build: string,
    tree: ArenaTree,
    rows: Map<string, Id<"arenaPages">>,
  ): TreeRead {
    return async (ranges) => {
      const pages = new Map<string, ArrayBuffer>();
      for (const span of ranges) {
        for (const page of await this.#range(fieldId, build, tree, span).collect()) {
          pages.set(page.position, page.bytes);
          rows.set(page.position, page._id);
        }
      }
      return pages;
    };
  }

  /**
   * The trees `root` names in `build` by their top nodes' digests — empty trees when there is no
   * root yet — and the causal page the build holds.
   */
  async #stand(fieldId: Id<"fields">, build: string, root: Omit<ArenaRoot, "causal"> | undefined) {
    const [causal] = await this.#range(fieldId, build, "root", ["causal", "causal"]).take(1);
    return {
      groups: root?.groups ?? Tree.empty,
      values: root === undefined ? Tree.empty : root.values,
      count: root?.count ?? 0,
      causal,
    };
  }

  /**
   * `frames` in the order a field places them, on a clock of their own: each once every group its
   * witness names is placed. A frame whose witness never resolves is left out, as a field refuses
   * it.
   */
  static placed(this: void, frames: readonly Frame[]): Placement[] {
    const [first] = frames;
    if (first === undefined) return [];
    const clock = new Clock(first.epoch, first.lineage);
    const out: Placement[] = [];
    let pending = [...frames];
    for (let progressed = true; progressed && pending.length > 0;) {
      progressed = false;
      const waiting: Frame[] = [];
      for (const frame of pending) {
        if (clock.missing(frame.witness)) {
          waiting.push(frame);
          continue;
        }
        const resolved = clock.advance(frame.group, frame.root, frame.witness);
        progressed = true;
        if (resolved === undefined || "refused" in resolved) continue;
        out.push({ frame, height: resolved.height, context: resolved.context });
      }
      pending = waiting;
    }
    return out;
  }

  /**
   * What `placed` (in delivery order) adds to the trees `stood` names, read through `read`: the
   * groups index's update and the values index's with its order pages, absent where the values
   * index stops. Throws a {@link Finding} when the trees disagree with the root.
   */
  static async step(
    this: void,
    stood: { readonly groups: string; readonly values?: string; readonly count: number },
    placed: readonly Placement[],
    read: { readonly groups: TreeRead; readonly values: TreeRead; readonly order: TreeRead },
    nodes: Nodes,
  ): Promise<{ groups: TreeUpdate; values: ArenaValues | undefined }> {
    const records = placed.map(({ frame, height }) => Arena.record(frame, height));
    const groups = await Arena.insert(stood.groups, records, read.groups);
    const values =
      stood.values === undefined
        ? undefined
        : await nodes.settle(
            async () =>
              await Arena.values(
                stood.values ?? Tree.empty,
                placed,
                { values: read.values, order: read.order },
                stood.count,
              ),
          );
    return { groups, values };
  }

  /**
   * The arena `placed` builds from nothing, folded in memory, with `clock` as its causal page:
   * what a restore's frames build, filed by a build later without folding them again. `undefined`
   * when the values index cannot keep them, which leaves the build to fold them.
   */
  static async fresh(
    this: void,
    placed: readonly Placement[],
    clock: ArrayBuffer,
    nodes: Nodes,
  ): Promise<Fresh | undefined> {
    const trees = new Map<ArenaTree, Map<string, ArrayBuffer>>(
      (["groups", "values", "order", "root"] as const).map((tree) => [tree, new Map()]),
    );
    const read =
      (tree: ArenaTree): TreeRead =>
      async (ranges) =>
        new Map(
          [...(trees.get(tree) ?? [])].filter(([position]) =>
            ranges.some(([first, last]) => position >= first && position <= last),
          ),
        );
    const write = (
      tree: ArenaTree,
      written: ReadonlyMap<string, Uint8Array>,
      removed: readonly string[] = [],
    ) => {
      const pages = trees.get(tree);
      if (pages === undefined) return;
      for (const position of removed) pages.delete(position);
      for (const [position, bytes] of written) pages.set(position, bytes.slice().buffer);
    };
    let stepped: Awaited<ReturnType<typeof Arena.step>>;
    try {
      stepped = await Arena.step(
        { groups: Tree.empty, values: Tree.empty, count: 0 },
        placed,
        { groups: read("groups"), values: read("values"), order: read("order") },
        nodes,
      );
    } catch (error) {
      if (error instanceof Finding) return undefined;
      throw error;
    }
    const { groups, values } = stepped;
    if (values === undefined) return undefined;
    write("groups", groups.written, groups.removed);
    write("values", values.update.written, values.update.removed);
    write("order", values.order);
    const causal = Arena.causal(clock);
    trees.get("root")?.set("causal", causal.bytes);
    return {
      root: {
        groups: groups.root,
        values: values.update.root,
        causal: causal.digest,
        count: placed.length,
      },
      pages: [...trees].flatMap(([tree, pages]) =>
        [...pages].map(([position, bytes]) => ({ tree, position, bytes })),
      ),
      values: read("values"),
    };
  }

  /** An arena's pages as one blob files them: each `tree u8 ‖ vu32 ‖ position ‖ vu32 ‖ bytes`. */
  static file(this: void, pages: Fresh["pages"]): Uint8Array {
    return concat(
      ...pages.map(({ tree, position, bytes }) => {
        const at = encoder.encode(position);
        return concat(
          Uint8Array.of(TREES.indexOf(tree)),
          vu32(at.length),
          at,
          vu32(bytes.byteLength),
          new Uint8Array(bytes),
        );
      }),
    );
  }

  /**
   * The whole pages `bytes` hold from their start, as {@link file} files them, and how many bytes
   * those span: a page the end cuts is left for the next read.
   */
  static filed(this: void, bytes: Uint8Array): { pages: Fresh["pages"]; read: number } {
    const reader = new ByteReader(bytes);
    const pages: Fresh["pages"][number][] = [];
    let read = 0;
    for (;;) {
      if (reader.rest.length === 0) return { pages, read };
      try {
        const tree = TREES[reader.byte()];
        const position = decoder.decode(reader.take(reader.vu32()));
        const page = reader.take(reader.vu32());
        if (tree === undefined) throw new Finding("a filed arena page names no tree");
        pages.push({ tree, position, bytes: page.slice().buffer });
      } catch (error) {
        if (error instanceof Refusal && error.code === "truncated") return { pages, read };
        throw error;
      }
      read = bytes.length - reader.rest.length;
    }
  }

  /**
   * The pages `frames` (in delivery order) add to the trees `root` names in `build`, and the root
   * they publish, with `clock` as its causal page when given. Throws a {@link Finding} when the
   * stored trees disagree with the root.
   */
  async #advance(
    fieldId: Id<"fields">,
    build: string,
    root: Omit<ArenaRoot, "causal"> | undefined,
    placed: readonly Placement[],
    clock: ArrayBuffer | undefined,
    nodes: Nodes,
  ) {
    const stood = await this.#stand(fieldId, build, root);
    const rows = {
      groups: new Map<string, Id<"arenaPages">>(),
      values: new Map<string, Id<"arenaPages">>(),
      order: new Map<string, Id<"arenaPages">>(),
    };
    const { groups, values } = await Arena.step(
      stood,
      placed,
      {
        groups: this.#reader(fieldId, build, "groups", rows.groups),
        values: this.#reader(fieldId, build, "values", rows.values),
        order: this.#reader(fieldId, build, "order", rows.order),
      },
      nodes,
    );
    const pages: ArenaPage[] = [];
    const removed: Id<"arenaPages">[] = [];
    const page = (tree: ArenaTree, position: string, bytes: Uint8Array | ArrayBuffer) => {
      const id = (tree === "root" ? stood.causal?._id : rows[tree].get(position)) ?? undefined;
      pages.push({
        tree,
        position,
        bytes: bytes instanceof Uint8Array ? bytes.slice().buffer : bytes,
        ...(id === undefined ? {} : { id }),
      });
    };
    const tree = (name: "groups" | "values", update: TreeUpdate) => {
      for (const [position, bytes] of update.written) page(name, position, bytes);
      for (const position of update.removed) {
        const id = rows[name].get(position);
        if (id === undefined) throw new Finding(`arena page ${position} is missing`);
        removed.push(id);
      }
    };
    tree("groups", groups);
    // Where the values index stops, no root names its pages any more, and collection takes them.
    if (values !== undefined) {
      tree("values", values.update);
      for (const [position, bytes] of values.order) page("order", position, bytes);
    }
    const causal = clock === undefined ? undefined : Arena.causal(clock);
    if (causal !== undefined) page("root", "causal", causal.bytes);
    return {
      root: {
        build,
        groups: groups.root,
        ...(values === undefined ? {} : { values: values.update.root }),
        count: stood.count + placed.length,
      },
      causal: causal?.digest,
      pages,
      removed,
    };
  }

  /**
   * The arena a fold publishes beside its checkpoint: the one `checkpoint` names with the tail
   * applied. A checkpoint without one (a restore's, or one holding a finding) has it rebuilt by
   * {@link build}, so the fold publishes none; a field's first fold starts one from nothing. The
   * tail's records are checked against the heights the push placed them at, and the causal page
   * is the fold's own clock.
   */
  async fold(
    field: Doc<"fields">,
    checkpoint: Doc<"checkpoints"> | undefined,
    appended: readonly Frame[],
    placed: ReadonlyMap<string, bigint>,
    clock: ArrayBuffer,
  ): Promise<ArenaFold> {
    const named = checkpoint?.arena;
    const stood = named !== undefined && "build" in named ? named : undefined;
    if (checkpoint !== undefined && stood === undefined) return { absent: true };
    try {
      const nodes = new Nodes(this.ctx, field, new Paths());
      const placements = await this.placements(field, appended, nodes);
      for (const { frame, height } of placements) {
        if (placed.get(frame.group.id) !== height) {
          throw new Finding(`arena record ${frame.group.id} disagrees with its placement`);
        }
      }
      const advanced = await this.#advance(
        field._id,
        stood?.build ?? `${field.epoch}`,
        stood,
        placements,
        clock,
        nodes,
      );
      if (advanced.causal === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "A fold's arena names no causal page.");
      return {
        root: { ...advanced.root, causal: advanced.causal },
        pages: advanced.pages,
        removed: advanced.removed,
      };
    } catch (error) {
      if (error instanceof Finding) return { finding: error.message };
      throw error;
    }
  }

  /** Write the pages an arena step computed: in place where it read a row, else new. */
  async #apply(
    this: Arena<MutationCtx>,
    fieldId: Id<"fields">,
    build: string,
    pages: readonly ArenaPage[],
    removed: readonly Id<"arenaPages">[],
  ): Promise<void> {
    for (const id of removed) await this.ctx.db.delete("arenaPages", id);
    for (const page of pages) {
      const row = { fieldId, build, tree: page.tree, position: page.position, bytes: page.bytes };
      if (page.id === undefined) await this.ctx.db.insert("arenaPages", row);
      else await this.ctx.db.replace("arenaPages", page.id, row);
    }
  }

  /**
   * Publish a fold's arena: its pages, and the root the checkpoint it folded names. A checkpoint
   * without one — its arena held a finding, or the fold stood on none — has one rebuilt.
   */
  async write(this: Arena<MutationCtx>, field: Doc<"fields">, arena: ArenaFold): Promise<Stood> {
    if ("root" in arena) {
      await this.#apply(field._id, arena.root.build, arena.pages, arena.removed);
      return arena.root;
    }
    await this.schedule(field);
    if (!("finding" in arena)) return undefined;
    console.error(`merge arena finding: ${arena.finding}`);
    return { finding: arena.finding };
  }

  /**
   * Start the field's rebuild unless one is in flight. The marker is read and written in this
   * transaction, so two schedules racing on one field serialize and one finds the other's.
   */
  async schedule(this: Arena<MutationCtx>, field: Doc<"fields">): Promise<void> {
    const running = await this.ctx.db
      .query("builds")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .first();
    if (running !== null) return;
    await this.ctx.db.insert("builds", {
      fieldId: field._id,
      epoch: field.epoch,
      offset: 0,
      count: 0,
    });
    await this.ctx.scheduler.runAfter(0, ARENA_BUILD, { fieldId: field._id });
  }

  /**
   * One bounded step of a field's rebuild: fold up to `budget` of its checkpoint's frames past the
   * marker's offset into the build the marker names, then reschedule; once the build has caught up
   * with the checkpoint, publish it there. A checkpoint's bytes are its frames in delivery order
   * and only ever grow within an epoch, so the build chases a checkpoint that folds keep extending.
   * A build whose field left the marker's epoch, or whose checkpoint has an arena, is abandoned
   * to collection. Whether collection has pages to take: a published build leaves the old ones
   * dead, and a step where the values index stops leaves its pages.
   */
  async build(
    this: Arena<MutationCtx>,
    field: Doc<"fields"> | null,
    checkpoint: Doc<"checkpoints"> | undefined,
    budget: number,
  ): Promise<boolean> {
    if (field === null) return false;
    const marker = await this.ctx.db
      .query("builds")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .first();
    if (marker === null) return false;
    const stood = checkpoint?.arena;
    if (
      field.detached ||
      field.epoch !== marker.epoch ||
      checkpoint === undefined ||
      (stood !== undefined && "build" in stood)
    ) {
      await this.ctx.db.delete("builds", marker._id);
      return false;
    }
    const build = marker._id;
    const root =
      marker.groups === undefined
        ? undefined
        : {
            build,
            groups: marker.groups,
            ...(marker.values === undefined ? {} : { values: marker.values }),
            count: marker.count,
          };
    try {
      if (checkpoint.restoredBlobId !== undefined && checkpoint.restored !== undefined) {
        await this.#copy(field, checkpoint, marker, checkpoint.restoredBlobId, checkpoint.restored);
        return false;
      }
      if (marker.offset === checkpoint.bytes) {
        const advanced = await this.#advance(
          field._id,
          build,
          root,
          [],
          checkpoint.clock,
          new Nodes(this.ctx, field, new Paths()),
        );
        await this.#apply(field._id, build, advanced.pages, advanced.removed);
        if (advanced.causal === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "A published arena names no causal page.");
        await this.ctx.db.patch("checkpoints", checkpoint._id, {
          arena: { ...advanced.root, causal: advanced.causal },
        });
        await this.ctx.db.delete("builds", marker._id);
        return true;
      }
      const remaining = checkpoint.bytes - marker.offset;
      const frames: Frame[] = [];
      let at = 0;
      // One chunk usually holds the step's frames; a longer read is spent only when it does not.
      for (let length = Math.min(WIRE_BLOB_CHUNK_BYTES, remaining); ; length *= 2) {
        const bytes = await new Blobs(this.ctx).range(
          checkpoint.blobId,
          marker.offset,
          Math.min(length, BUILD_BYTES, remaining),
        );
        frames.length = 0;
        at = 0;
        let spent = 0;
        while (spent < budget && at + 4 <= bytes.length) {
          const size = new DataView(bytes.buffer, bytes.byteOffset + at).getUint32(0, false);
          if (at + 4 + size > bytes.length) break;
          const frame = Frame.decode(bytes.subarray(at + 4, at + 4 + size));
          frames.push(frame);
          spent += Arena.weight(frame);
          at += 4 + size;
        }
        if (spent >= budget || bytes.length >= Math.min(BUILD_BYTES, remaining)) break;
      }
      if (frames.length === 0)
        throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint holds a truncated frame.");
      const nodes = new Nodes(this.ctx, field, new Paths());
      const advanced = await this.#advance(
        field._id,
        build,
        root,
        await this.placements(field, frames, nodes),
        undefined,
        nodes,
      );
      await this.#apply(field._id, build, advanced.pages, advanced.removed);
      await this.ctx.db.patch("builds", marker._id, {
        offset: marker.offset + at,
        groups: advanced.root.groups,
        values: advanced.root.values,
        count: advanced.root.count,
      });
      await this.ctx.scheduler.runAfter(0, ARENA_BUILD, { fieldId: field._id });
      return root?.values !== undefined && advanced.root.values === undefined;
    } catch (error) {
      if (!(error instanceof Finding)) throw error;
      console.error(`merge arena finding: ${error.message}`);
      await this.ctx.db.delete("builds", marker._id);
      return false;
    }
  }

  /**
   * One bounded step copying a restored arena's filed pages into the marker's build. Once every one
   * is copied, the marker stands on their roots at the frames they cover and the checkpoint no
   * longer names them; the build then folds what folds appended since, as any rebuild does.
   */
  async #copy(
    this: Arena<MutationCtx>,
    field: Doc<"fields">,
    checkpoint: Doc<"checkpoints">,
    marker: Doc<"builds">,
    blobId: Id<"blobs">,
    restored: NonNullable<Doc<"checkpoints">["restored"]>,
  ): Promise<void> {
    const blobs = new Blobs(this.ctx);
    const length = Math.min(BUILD_BYTES, restored.bytes - marker.offset);
    const { pages, read } = Arena.filed(await blobs.range(blobId, marker.offset, length));
    if (read === 0 && length > 0) throw new Finding("a filed arena page outgrows a build step");
    for (const page of pages) {
      await this.ctx.db.insert("arenaPages", { fieldId: field._id, build: marker._id, ...page });
    }
    const offset = marker.offset + read;
    if (offset < restored.bytes) {
      await this.ctx.db.patch("builds", marker._id, { offset });
    } else {
      await this.ctx.db.patch("builds", marker._id, {
        offset: restored.frames,
        groups: restored.groups,
        values: restored.values,
        count: restored.count,
      });
      await this.ctx.db.patch("checkpoints", checkpoint._id, {
        restoredBlobId: undefined,
        restored: undefined,
      });
      const filed = await this.ctx.db.get("blobs", blobId);
      await blobs.remove(blobId, checkpoint._id, (filed?.chunks ?? 0) + 2);
    }
    await this.ctx.scheduler.runAfter(0, ARENA_BUILD, { fieldId: field._id });
  }

  /**
   * One bounded step of collecting a field's dead arena pages: those of every build but the one
   * its current checkpoint names, the one a rebuild in flight writes, and the one a first fold
   * starts, and the values and order pages of a live build whose values index stopped. At most
   * `limit` rows a call; `isDone` once none remain.
   */
  async collect(
    this: Arena<MutationCtx>,
    field: Doc<"fields">,
    current: Doc<"checkpoints"> | undefined,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const marker = await this.ctx.db
      .query("builds")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .first();
    const stood = current?.arena;
    const live = new Set<string>([
      ...(stood !== undefined && "build" in stood ? [stood.build] : []),
      ...(marker === null ? [] : [marker._id]),
      ...(current === undefined ? [`${field.epoch}`] : []),
    ]);
    const stopped = [
      ...(stood !== undefined && "build" in stood && stood.values === undefined
        ? [stood.build]
        : []),
      ...(marker !== null && marker.groups !== undefined && marker.values === undefined
        ? [marker._id]
        : []),
    ];
    let deleted = 0;
    for (const build of stopped) {
      for (const tree of ["values", "order"] as const) {
        const dead = await this.#range(field._id, build, tree).take(limit - deleted + 1);
        for (const held of dead.slice(0, limit - deleted)) {
          await this.ctx.db.delete("arenaPages", held._id);
        }
        if (dead.length > limit - deleted) return { deleted: limit, isDone: false };
        deleted += dead.length;
      }
    }
    let after: string | undefined;
    for (;;) {
      const next = await this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_build_and_tree_and_position", (q) =>
          after === undefined
            ? q.eq("fieldId", field._id)
            : q.eq("fieldId", field._id).gt("build", after),
        )
        .first();
      if (next === null) return { deleted, isDone: true };
      after = next.build;
      if (live.has(next.build)) continue;
      if (deleted >= limit) return { deleted, isDone: false };
      const dead = await this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_build_and_tree_and_position", (q) =>
          q.eq("fieldId", field._id).eq("build", next.build),
        )
        .take(limit - deleted + 1);
      for (const held of dead.slice(0, limit - deleted)) {
        await this.ctx.db.delete("arenaPages", held._id);
      }
      if (dead.length > limit - deleted) return { deleted: limit, isDone: false };
      deleted += dead.length;
    }
  }
}
