import { internal } from "../_generated/api";
import { sha256Digest } from "../../lib/sha";
import { compareBytes, hex } from "../../merge/identity";
import type { MergeScalar } from "../../merge/model";
import { containerKind } from "../../merge/operation";
import { record } from "../../lib/record";
import { comparePriority } from "../../merge/state";
import { Frame } from "../../merge/frame";
import { Blobs } from "../blob";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";

/**
 * A leaf holds at most this many entries and bytes; past either it splits on the next bit of its
 * keys' hashes, and it merges into its parent once the parent's whole subtree fits again. A fold
 * touches at most one leaf per unit of its budget, so these bound what one fold reads and writes.
 */
const LEAF_ENTRIES = 64;
export const LEAF_BYTES = 8 * 1024;
/**
 * Index ranges one read of a tree's leaves may spend. Touched leaves that sit side by side share a
 * range; runs are joined across untouched leaves only past this many, so a fold rarely reads a
 * leaf it does not touch.
 */
export const RANGES = 256;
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

/** One group as the arena indexes it: every field is a function of the group's frame alone. */
export interface ArenaRecord {
  readonly id: string;
  /** One past the greatest height the group's context leaves claim: where every replica places it. */
  readonly height: bigint;
  readonly root: string;
  readonly frame: string;
}

/** One leaf as its tree's directory names it: where it sits, its digest, and what it holds. */
export interface ArenaLeaf {
  readonly position: string;
  readonly digest: string;
  readonly count: number;
  readonly size: number;
}

/** A tree after an update: its directory and root, the leaves it rewrites and those it drops. */
export interface ArenaUpdate {
  readonly directory: readonly ArenaLeaf[];
  readonly root: string;
  readonly written: ReadonlyMap<string, Uint8Array>;
  readonly removed: readonly string[];
}

/** Reads the leaves of one tree that fall in each inclusive `[first, last]` position range. */
export type ArenaRead = (
  ranges: readonly (readonly [string, string])[],
) => Promise<ReadonlyMap<string, ArrayBuffer>>;

/** The roots a checkpoint names: its build, each tree's directory digest, and its group count. */
export interface ArenaRoot {
  readonly build: string;
  readonly groups: string;
  /** The cell and map values index; absent once a group carries what it does not keep yet. */
  readonly values?: string;
  readonly causal: string;
  readonly count: number;
}

export type ArenaTree = "groups" | "values" | "root";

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

/** An arena that disagrees with the history it names; never thrown past the fold that finds it. */
export class Finding extends Error {}

const digestOf = (bytes: Uint8Array): string =>
  hex(sha256Digest(concat(encoder.encode("arena/page\0"), bytes)));

const concat = (left: Uint8Array, right: Uint8Array): Uint8Array => {
  const out = new Uint8Array(left.length + right.length);
  out.set(left);
  out.set(right, left.length);
  return out;
};

/** A key's hash as a string of bits: a leaf's position is a prefix of every key it holds. */
const bits = (key: string): string =>
  Array.from(sha256Digest(encoder.encode(key)), (byte) => byte.toString(2).padStart(8, "0")).join(
    "",
  );

const sizeOf = (key: string, payload: string): number =>
  encoder.encode(key).length + encoder.encode(payload).length;

const fits = (count: number, size: number): boolean =>
  count <= 1 || (count <= LEAF_ENTRIES && size <= LEAF_BYTES);

const byKey = ([left]: readonly [string, unknown], [right]: readonly [string, unknown]) =>
  left < right ? -1 : left > right ? 1 : 0;

const byPosition = (left: ArenaLeaf, right: ArenaLeaf) =>
  left.position < right.position ? -1 : left.position > right.position ? 1 : 0;

/** A value read back from a values page, or `undefined` for anything `MergeScalar` does not spell. */
const scalar = (value: unknown): MergeScalar | undefined => {
  const fields = record(value);
  if (fields === undefined) return undefined;
  const text = (name: string) => (typeof fields[name] === "string" ? fields[name] : undefined);
  switch (fields.type) {
    case "null":
      return { type: "null" };
    case "boolean":
      return typeof fields.value === "boolean"
        ? { type: "boolean", value: fields.value }
        : undefined;
    case "string":
    case "integer": {
      const held = text("value");
      return held === undefined ? undefined : { type: fields.type, value: held };
    }
    case "float": {
      const bits = text("bits");
      return bits === undefined ? undefined : { type: "float", bits };
    }
    case "bytes": {
      const base64 = text("base64");
      return base64 === undefined ? undefined : { type: "bytes", base64 };
    }
    case "container": {
      const containerId = text("containerId");
      const kind = containerKind(fields.kind);
      if (containerId === undefined || kind === undefined) return undefined;
      return { type: "container", containerId, kind };
    }
    case "array": {
      if (!Array.isArray(fields.items)) return undefined;
      const items = fields.items.map(scalar);
      return items.every((item) => item !== undefined)
        ? { type: "array", items: items.flatMap((item) => (item === undefined ? [] : [item])) }
        : undefined;
    }
    case "object": {
      if (!Array.isArray(fields.entries)) return undefined;
      const entries = fields.entries.map((entry: unknown) => {
        const pair = record(entry);
        const held = pair === undefined ? undefined : scalar(pair.value);
        return pair === undefined || typeof pair.key !== "string" || held === undefined
          ? undefined
          : { key: pair.key, value: held };
      });
      return entries.every((entry) => entry !== undefined)
        ? {
            type: "object",
            entries: entries.flatMap((entry) => (entry === undefined ? [] : [entry])),
          }
        : undefined;
    }
    default:
      return undefined;
  }
};

/** One assignment a values slot still holds: its identity, its priority, and what it assigns. */
interface Live {
  readonly id: string;
  readonly group: string;
  readonly height: bigint;
  readonly actor: string;
  readonly counter: bigint;
  readonly ordinal: bigint;
  readonly value: MergeScalar;
}

const Live = {
  encode(live: readonly Live[]): string {
    return JSON.stringify(
      live
        .toSorted((left, right) => (left.id < right.id ? -1 : 1))
        .map((held) => [
          held.id,
          held.group,
          held.height.toString(),
          held.actor,
          held.counter.toString(),
          held.ordinal.toString(),
          held.value,
        ]),
    );
  },

  decode(payload: string): Live[] {
    const parsed: unknown = JSON.parse(payload);
    if (!Array.isArray(parsed)) throw new Finding("arena value slot is malformed");
    return parsed.map((entry: unknown) => {
      const [id, group, height, actor, counter, ordinal, value]: unknown[] = Array.isArray(entry)
        ? entry
        : [];
      const held = scalar(value);
      if (
        typeof id !== "string" ||
        typeof group !== "string" ||
        typeof actor !== "string" ||
        typeof height !== "string" ||
        typeof counter !== "string" ||
        typeof ordinal !== "string" ||
        ![height, counter, ordinal].every((digits) => /^(0|[1-9][0-9]*)$/.test(digits)) ||
        held === undefined
      ) {
        throw new Finding("arena value slot is malformed");
      }
      return {
        id,
        group,
        height: BigInt(height),
        actor,
        counter: BigInt(counter),
        ordinal: BigInt(ordinal),
        value: held,
      };
    });
  },

  /** The assignment of greatest `[height, actor, counter, ordinal]`, as `State` ranks them. */
  winner(live: readonly Live[]): Live | undefined {
    return live.reduce<Live | undefined>(
      (best, held) =>
        best === undefined ||
        comparePriority(
          [best.height, best.actor, best.counter, best.ordinal],
          [held.height, held.actor, held.counter, held.ordinal],
        ) < 0
          ? held
          : best,
      undefined,
    );
  },
};

type Changes = ReadonlyMap<string, (held: string | undefined) => string | undefined>;

/** Bytes of history one rebuild step reads: more than any one frame, so a step always advances. */
const BUILD_BYTES = 2 * 1024 * 1024;

/**
 * The materialized-state index of one field epoch (C2), derived from the history checkpoint that
 * names it, never read to serve and never authoritative. Each tree is a directory of leaves keyed
 * by position — a prefix of the bits of their keys' hashes — whose shape is a function of the set
 * of entries alone (a leaf splits past its bounds and merges back once its parent fits), so every
 * delivery order, fold cadence and rebuild of one history publishes the same root. Pages are rows
 * keyed by position, so a fold reads its touched leaves in a few ranges and rewrites them in place.
 */
export class Arena<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  static record(this: void, frame: Frame): ArenaRecord {
    return {
      id: frame.group.id,
      height:
        frame.context.leaves.reduce((top, leaf) => (leaf.height > top ? leaf.height : top), 0n) +
        1n,
      root: frame.root,
      frame: hex(sha256Digest(frame.bytes)),
    };
  }

  /** What folding a frame spends of a fold's budget: its operations, and the frame itself. */
  static weight(this: void, frame: Frame): number {
    return frame.group.operations.length + 1;
  }

  /** The causal page: the clock's leaves in actor order beside the root they digest to. */
  static causal(clock: ArrayBuffer): { digest: string; bytes: ArrayBuffer } {
    const parsed = record(JSON.parse(decoder.decode(clock)));
    const root = parsed?.root;
    const stored: unknown[] | undefined = Array.isArray(parsed?.leaves) ? parsed.leaves : undefined;
    const leaves = (stored ?? []).map(leaf).filter((each) => each !== undefined);
    if (typeof root !== "string" || stored === undefined || leaves.length !== stored.length) {
      throw new Error("A stored clock is not a root and its leaves.");
    }
    const bytes = encoder.encode(
      JSON.stringify([root, leaves.toSorted(([left], [right]) => (left < right ? -1 : 1))]),
    );
    return { digest: digestOf(bytes), bytes: bytes.slice().buffer };
  }

  static directory(this: void, leaves: readonly ArenaLeaf[]): Uint8Array {
    return encoder.encode(
      JSON.stringify(
        leaves
          .toSorted(byPosition)
          .map((held) => [held.position, held.digest, held.count, held.size]),
      ),
    );
  }

  /** The digest a checkpoint names a tree by: its directory's. */
  static root(this: void, leaves: readonly ArenaLeaf[]): string {
    return digestOf(Arena.directory(leaves));
  }

  /** The directory `bytes` spell, checked against the digest `root` names it by. */
  static leaves(this: void, bytes: ArrayBuffer, root: string): ArenaLeaf[] {
    const view = new Uint8Array(bytes);
    if (digestOf(view) !== root) throw new Finding(`arena directory ${root} is corrupt`);
    const parsed: unknown = JSON.parse(decoder.decode(view));
    if (!Array.isArray(parsed)) throw new Finding("arena directory is malformed");
    const leaves = parsed.map((entry: unknown): ArenaLeaf => {
      const [position, digest, count, size]: unknown[] = Array.isArray(entry) ? entry : [];
      if (
        typeof position !== "string" ||
        !/^[01]*$/.test(position) ||
        typeof digest !== "string" ||
        typeof count !== "number" ||
        typeof size !== "number"
      ) {
        throw new Finding("arena directory is malformed");
      }
      return { position, digest, count, size };
    });
    for (const [index, held] of leaves.entries()) {
      const next = leaves[index + 1];
      if (
        next !== undefined &&
        (held.position >= next.position || next.position.startsWith(held.position))
      ) {
        throw new Finding("arena directory is malformed");
      }
    }
    return leaves;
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

  /**
   * At most `limit` inclusive position ranges covering every `wanted` position of `order` (a
   * directory's positions, ascending). Runs are joined across the fewest positions not wanted
   * until they fit, so the read spends the fewest extra documents its budget allows.
   */
  static ranges(
    order: readonly string[],
    wanted: ReadonlySet<string>,
    limit = RANGES,
  ): [string, string][] {
    const at = order.flatMap((position, index) => (wanted.has(position) ? [index] : []));
    const gaps = at.slice(1).map((index, gap) => ({ gap, width: index - (at[gap] ?? 0) - 1 }));
    const apart = gaps.filter(({ width }) => width > 0);
    const joined = new Set([
      ...gaps.filter(({ width }) => width === 0).map(({ gap }) => gap),
      ...apart
        .toSorted((left, right) => left.width - right.width || left.gap - right.gap)
        .slice(0, Math.max(0, apart.length + 1 - limit))
        .map(({ gap }) => gap),
    ]);
    const ranges: [string, string][] = [];
    let start = at[0];
    for (const [index, position] of at.entries()) {
      if (joined.has(index)) continue;
      ranges.push([order[start ?? 0] ?? "", order[position] ?? ""]);
      start = at[index + 1];
    }
    return ranges;
  }

  /** A leaf's entries, checked against the directory entry that names it. */
  static #entries(bytes: ArrayBuffer | undefined, named: ArenaLeaf): Map<string, string> {
    if (bytes === undefined) throw new Finding(`arena leaf ${named.position} is missing`);
    const view = new Uint8Array(bytes);
    if (digestOf(view) !== named.digest) {
      throw new Finding(`arena leaf ${named.position} is corrupt`);
    }
    const held: unknown = JSON.parse(decoder.decode(view));
    if (!Array.isArray(held)) throw new Finding("arena leaf is malformed");
    const entries = new Map<string, string>();
    let previous: string | undefined;
    let size = 0;
    for (const entry of held) {
      const [key, payload]: unknown[] = Array.isArray(entry) ? entry : [];
      if (typeof key !== "string" || typeof payload !== "string") {
        throw new Finding("arena entry is malformed");
      }
      if (!bits(key).startsWith(named.position)) {
        throw new Finding(`arena entry ${key} sits outside its leaf`);
      }
      if (previous !== undefined && previous >= key) {
        throw new Finding(`arena entry ${key} is out of order`);
      }
      previous = key;
      size += sizeOf(key, payload);
      entries.set(key, payload);
    }
    if (entries.size === 0 || entries.size !== named.count || size !== named.size) {
      throw new Finding(`arena leaf ${named.position} disagrees with its directory`);
    }
    return entries;
  }

  static #leaf(position: string, entries: ReadonlyMap<string, string>) {
    const bytes = encoder.encode(JSON.stringify([...entries].toSorted(byKey)));
    let size = 0;
    for (const [key, payload] of entries) size += sizeOf(key, payload);
    return { bytes, named: { position, digest: digestOf(bytes), count: entries.size, size } };
  }

  /**
   * The tree whose directory is `directory` after applying `changes`, reading leaves through
   * `read`: each change maps the entry its key holds (or `undefined`) to the one it holds after (or
   * `undefined` to drop it). A key lives in the leaf its hash bits extend, or, where none does, in a
   * new leaf beneath the deepest interior position they reach. A leaf whose bytes do not digest to
   * the name the directory gives it is a finding: the arena is dropped, never trusted.
   */
  static async update(
    directory: readonly ArenaLeaf[],
    changes: Changes,
    read: ArenaRead,
  ): Promise<ArenaUpdate> {
    const named = new Map(directory.map((held) => [held.position, held]));
    const order = directory.map((held) => held.position).toSorted();
    const interior = new Set<string>();
    for (const position of order) {
      for (let depth = 0; depth < position.length; depth += 1) {
        interior.add(position.slice(0, depth));
      }
    }
    const loaded = new Map<string, Map<string, string>>();
    const fetch = async (positions: Iterable<string>) => {
      const missing = new Set(
        [...positions].filter((position) => named.has(position) && !loaded.has(position)),
      );
      if (missing.size === 0) return;
      const pages = await read(Arena.ranges(order, missing));
      for (const position of missing) {
        const held = named.get(position);
        if (held !== undefined) loaded.set(position, Arena.#entries(pages.get(position), held));
      }
    };
    const homes = new Map<string, string[]>();
    for (const key of changes.keys()) {
      const hashed = bits(key);
      let home = "";
      while (interior.has(home)) home = hashed.slice(0, home.length + 1);
      homes.set(home, [...(homes.get(home) ?? []), key]);
    }
    await fetch(homes.keys());

    const next = new Map<string, { readonly count: number; readonly size: number }>(named);
    const contents = new Map<string, Map<string, string>>();
    const place = (position: string, entries: Map<string, string>) => {
      if (entries.size === 0) return;
      let size = 0;
      for (const [key, payload] of entries) size += sizeOf(key, payload);
      if (fits(entries.size, size)) {
        contents.set(position, entries);
        next.set(position, { count: entries.size, size });
        return;
      }
      const halves = [new Map<string, string>(), new Map<string, string>()] as const;
      for (const [key, payload] of entries) {
        halves[bits(key)[position.length] === "0" ? 0 : 1].set(key, payload);
      }
      place(`${position}0`, halves[0]);
      place(`${position}1`, halves[1]);
    };
    const shrunk: string[] = [];
    for (const [home, keys] of homes) {
      const held = new Map(loaded.get(home) ?? []);
      let delta = 0;
      for (const key of keys) {
        const before = held.get(key);
        const after = changes.get(key)?.(before);
        if (before !== undefined) delta -= sizeOf(key, before);
        if (after === undefined) held.delete(key);
        else {
          held.set(key, after);
          delta += sizeOf(key, after);
        }
      }
      next.delete(home);
      place(home, held);
      if (held.size < (loaded.get(home)?.size ?? 0) || delta < 0) shrunk.push(home);
    }
    // A leaf that lost entries may leave an ancestor whose whole subtree fits one leaf again: the
    // highest such ancestor takes every leaf beneath it, so the shape is the entry set's alone.
    for (const home of shrunk) {
      let top: string | undefined;
      for (let depth = home.length - 1; depth >= 0; depth -= 1) {
        const parent = home.slice(0, depth);
        let count = 0;
        let size = 0;
        for (const [position, held] of next) {
          if (!position.startsWith(parent)) continue;
          count += held.count;
          size += held.size;
        }
        if (!fits(count, size)) break;
        top = parent;
      }
      if (top === undefined) continue;
      const under = [...next.keys()].filter((position) => position.startsWith(top));
      await fetch(under.filter((position) => !contents.has(position)));
      const merged = new Map<string, string>();
      for (const position of under) {
        for (const [key, payload] of contents.get(position) ?? loaded.get(position) ?? []) {
          merged.set(key, payload);
        }
        next.delete(position);
        contents.delete(position);
      }
      place(top, merged);
    }

    const written = new Map<string, Uint8Array>();
    const leaves: ArenaLeaf[] = [];
    for (const position of next.keys()) {
      const entries = contents.get(position);
      const held = named.get(position);
      if (entries === undefined) {
        if (held !== undefined) leaves.push(held);
        continue;
      }
      const { bytes, named: made } = Arena.#leaf(position, entries);
      leaves.push(made);
      if (held?.digest !== made.digest) written.set(position, bytes);
    }
    leaves.sort(byPosition);
    return {
      directory: leaves,
      root: Arena.root(leaves),
      written,
      removed: order.filter((position) => !next.has(position)),
    };
  }

  /** The groups index after inserting `records`; a record it already holds is a finding. */
  static async insert(
    directory: readonly ArenaLeaf[],
    records: readonly ArenaRecord[],
    read: ArenaRead,
  ): Promise<ArenaUpdate> {
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const record of records) {
      if (changes.has(record.id)) throw new Finding(`arena already holds ${record.id}`);
      changes.set(record.id, (held) => {
        if (held !== undefined) throw new Finding(`arena already holds ${record.id}`);
        return JSON.stringify([record.height.toString(), record.root, record.frame]);
      });
    }
    return await Arena.update(directory, changes, read);
  }

  /**
   * Every entry the tree holds, in key order, read whole and checked: each leaf digests to the
   * name the directory gives it, holds only keys its position prefixes, and sits where the tree's
   * shape puts it — none past its bounds, and none whose parent's whole subtree fits one leaf.
   */
  static async entries(
    directory: readonly ArenaLeaf[],
    read: ArenaRead,
  ): Promise<[string, string][]> {
    const first = directory[0];
    const last = directory.at(-1);
    if (first === undefined || last === undefined) return [];
    const pages = await read([[first.position, last.position]]);
    const out: [string, string][] = [];
    for (const held of directory) {
      if (!fits(held.count, held.size)) {
        throw new Finding(`arena leaf ${held.position} is past its bounds`);
      }
      if (held.position !== "") {
        const parent = held.position.slice(0, -1);
        const under = directory.filter((other) => other.position.startsWith(parent));
        const count = under.reduce((total, other) => total + other.count, 0);
        const size = under.reduce((total, other) => total + other.size, 0);
        if (fits(count, size)) throw new Finding(`arena leaf ${held.position} should merge`);
      }
      out.push(...Arena.#entries(pages.get(held.position), held));
    }
    return out.toSorted(byKey);
  }

  /** Every record the groups index holds, checked as {@link entries} reads. */
  static async records(directory: readonly ArenaLeaf[], read: ArenaRead): Promise<ArenaRecord[]> {
    return (await Arena.entries(directory, read)).map(([id, payload]) => {
      const parsed: unknown = JSON.parse(payload);
      const [height, root, frame]: unknown[] = Array.isArray(parsed) ? parsed : [];
      if (
        typeof height !== "string" ||
        typeof root !== "string" ||
        typeof frame !== "string" ||
        !/^(0|[1-9][0-9]*)$/.test(height)
      ) {
        throw new Finding("arena record is malformed");
      }
      return { id, height: BigInt(height), root, frame };
    });
  }

  /**
   * The values index after the groups `placed` (in delivery order, each with the height it was
   * placed at) are applied: per cell and per map key, every assignment no retraction has covered,
   * pruned of the ones an assignment standing after them supersedes. Its winner is the one of
   * greatest priority. `undefined` when a group carries an operation this index does not keep
   * yet; the index then stays absent until a rebuild.
   */
  static async values(
    directory: readonly ArenaLeaf[],
    placed: readonly { readonly frame: Frame; readonly height: bigint }[],
    read: ArenaRead,
  ): Promise<ArenaUpdate | undefined> {
    const steps = new Map<string, ((live: Live[]) => Live[])[]>();
    const step = (slot: string, apply: (live: Live[]) => Live[]) =>
      steps.set(slot, [...(steps.get(slot) ?? []), apply]);
    for (const { frame, height } of placed) {
      const { group } = frame;
      const seen = new Map(frame.context.leaves.map((leaf) => [hex(leaf.actor), leaf.counter]));
      const before = (live: Live, ordinal: bigint) =>
        (live.group === group.id && live.ordinal < ordinal) ||
        (seen.get(live.actor) ?? -1n) >= live.counter;
      for (const operation of group.operations) {
        const ordinal = BigInt(operation.id.split(":")[2] ?? "0");
        switch (operation.type) {
          case "containerCreate":
            if (operation.kind !== "cell" && operation.kind !== "map") return undefined;
            break;
          case "cellAssign":
          case "mapAssign": {
            const assigned: Live = {
              id: operation.id,
              group: group.id,
              height,
              actor: group.actorId,
              counter: BigInt(group.counter),
              ordinal,
              value: operation.value,
            };
            step(
              JSON.stringify(
                operation.type === "cellAssign"
                  ? [operation.containerId]
                  : [operation.containerId, operation.key],
              ),
              (live) => [...live.filter((held) => !before(held, ordinal)), assigned],
            );
            break;
          }
          case "mapRetract":
            step(JSON.stringify([operation.containerId, operation.key]), (live) =>
              live.filter((held) => !before(held, ordinal)),
            );
            break;
          default:
            return undefined;
        }
      }
    }
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const [slot, applied] of steps) {
      changes.set(slot, (held) => {
        const live = applied.reduce(
          (current, apply) => apply(current),
          held === undefined ? [] : Live.decode(held),
        );
        return live.length === 0 ? undefined : Live.encode(live);
      });
    }
    return await Arena.update(directory, changes, read);
  }

  /**
   * What the values index reads as, per container, in the shape `State` observes a cell or a map:
   * the live assignment of greatest priority wins each slot.
   */
  static async observations(
    directory: readonly ArenaLeaf[],
    read: ArenaRead,
  ): Promise<Record<string, unknown>> {
    const cells: Record<string, unknown> = {};
    const maps = new Map<string, { key: string; value: MergeScalar }[]>();
    for (const [slot, payload] of await Arena.entries(directory, read)) {
      const parsed: unknown = JSON.parse(slot);
      const [container, key]: unknown[] = Array.isArray(parsed) ? parsed : [];
      if (typeof container !== "string") throw new Finding("arena value slot is malformed");
      const winner = Live.winner(Live.decode(payload));
      if (winner === undefined) throw new Finding(`arena value slot ${slot} is empty`);
      if (key === undefined) {
        cells[container] = { kind: "cell", assigned: true, value: winner.value };
      } else if (typeof key === "string") {
        maps.set(container, [...(maps.get(container) ?? []), { key, value: winner.value }]);
      } else throw new Finding("arena value slot is malformed");
    }
    const out: Record<string, unknown> = { ...cells };
    for (const [container, entries] of maps) {
      out[container] = {
        kind: "map",
        entries: entries.toSorted((left, right) =>
          compareBytes(encoder.encode(left.key), encoder.encode(right.key)),
        ),
      };
    }
    return out;
  }

  #range(fieldId: Id<"fields">, build: string, tree: ArenaTree, span?: readonly [string, string]) {
    return this.ctx.db
      .query("arenaPages")
      .withIndex("by_fieldid_and_build_and_tree_and_position", (q) => {
        const range = q.eq("fieldId", fieldId).eq("build", build).eq("tree", tree);
        return span === undefined ? range : range.gte("position", span[0]).lte("position", span[1]);
      });
  }

  /** A reader of one tree's leaves that remembers the row of every leaf it read. */
  #reader(
    fieldId: Id<"fields">,
    build: string,
    tree: ArenaTree,
    rows: Map<string, Id<"arenaPages">>,
  ): ArenaRead {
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
   * The trees `root` names in `build`, read from their directory pages and checked against its
   * digests; empty trees when there is no root yet.
   */
  async #stand(fieldId: Id<"fields">, build: string, root: Omit<ArenaRoot, "causal"> | undefined) {
    const rows = new Map<string, Doc<"arenaPages">>();
    for (const page of await this.#range(fieldId, build, "root").collect()) {
      rows.set(page.position, page);
    }
    const tree = (name: "groups" | "values", digest: string | undefined) => {
      if (root === undefined || digest === undefined) return [];
      const page = rows.get(name);
      if (page === undefined) throw new Finding(`arena directory ${name} is missing`);
      return Arena.leaves(page.bytes, digest);
    };
    return {
      groups: tree("groups", root?.groups),
      values:
        root === undefined || root.values !== undefined ? tree("values", root?.values) : undefined,
      count: root?.count ?? 0,
      rows,
    };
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
    frames: readonly Frame[],
    clock: ArrayBuffer | undefined,
  ) {
    const stood = await this.#stand(fieldId, build, root);
    const rows = {
      groups: new Map<string, Id<"arenaPages">>(),
      values: new Map<string, Id<"arenaPages">>(),
    };
    const records = frames.map(Arena.record);
    const groups = await Arena.insert(
      stood.groups,
      records,
      this.#reader(fieldId, build, "groups", rows.groups),
    );
    const values =
      stood.values === undefined
        ? undefined
        : await Arena.values(
            stood.values,
            frames.map((frame, index) => ({ frame, height: records[index]?.height ?? 0n })),
            this.#reader(fieldId, build, "values", rows.values),
          );
    const pages: ArenaPage[] = [];
    const removed: Id<"arenaPages">[] = [];
    const page = (tree: ArenaTree, position: string, bytes: Uint8Array | ArrayBuffer) => {
      const id =
        (tree === "root" ? stood.rows.get(position)?._id : rows[tree].get(position)) ?? undefined;
      pages.push({
        tree,
        position,
        bytes: bytes instanceof Uint8Array ? bytes.slice().buffer : bytes,
        ...(id === undefined ? {} : { id }),
      });
    };
    const tree = (name: "groups" | "values", update: ArenaUpdate) => {
      for (const [position, bytes] of update.written) page(name, position, bytes);
      for (const position of update.removed) {
        const id = rows[name].get(position);
        if (id === undefined) throw new Finding(`arena leaf ${position} is missing`);
        removed.push(id);
      }
      page("root", name, Arena.directory(update.directory));
    };
    tree("groups", groups);
    if (values !== undefined) tree("values", values);
    else if (stood.values !== undefined) {
      // The values index stops here, and its pages go with it: none outlives the root naming it.
      for (const held of await this.#range(fieldId, build, "values").collect()) {
        removed.push(held._id);
      }
      const directory = stood.rows.get("values");
      if (directory !== undefined) removed.push(directory._id);
    }
    const causal = clock === undefined ? undefined : Arena.causal(clock);
    if (causal !== undefined) page("root", "causal", causal.bytes);
    return {
      root: {
        build,
        groups: groups.root,
        ...(values === undefined ? {} : { values: values.root }),
        count: stood.count + frames.length,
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
      for (const frame of appended) {
        if (placed.get(frame.group.id) !== Arena.record(frame).height) {
          throw new Finding(`arena record ${frame.group.id} disagrees with its placement`);
        }
      }
      const advanced = await this.#advance(
        field._id,
        stood?.build ?? `${field.epoch}`,
        stood,
        appended,
        clock,
      );
      if (advanced.causal === undefined) throw new Error("A fold's arena names no causal page.");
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
    await this.ctx.scheduler.runAfter(0, internal.protocol.arenaBuild, { fieldId: field._id });
  }

  /**
   * One bounded step of a field's rebuild: fold up to `budget` of its checkpoint's frames past the
   * marker's offset into the build the marker names, then reschedule; once the build has caught up
   * with the checkpoint, publish it there. A checkpoint's bytes are its frames in delivery order
   * and only ever grow within an epoch, so the build chases a checkpoint that folds keep extending.
   * A build whose field left the marker's epoch, or whose checkpoint has an arena, is abandoned
   * to collection.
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
      if (marker.offset === checkpoint.bytes) {
        const advanced = await this.#advance(field._id, build, root, [], checkpoint.clock);
        await this.#apply(field._id, build, advanced.pages, advanced.removed);
        if (advanced.causal === undefined)
          throw new Error("A published arena names no causal page.");
        await this.ctx.db.patch("checkpoints", checkpoint._id, {
          arena: { ...advanced.root, causal: advanced.causal },
        });
        await this.ctx.db.delete("builds", marker._id);
        return true;
      }
      const bytes = await new Blobs(this.ctx).range(
        checkpoint.blobId,
        marker.offset,
        Math.min(BUILD_BYTES, checkpoint.bytes - marker.offset),
      );
      const frames: Frame[] = [];
      let at = 0;
      let spent = 0;
      while (spent < budget && at + 4 <= bytes.length) {
        const size = new DataView(bytes.buffer, bytes.byteOffset + at).getUint32(0, false);
        if (at + 4 + size > bytes.length) break;
        const frame = Frame.decode(bytes.subarray(at + 4, at + 4 + size));
        frames.push(frame);
        spent += Arena.weight(frame);
        at += 4 + size;
      }
      if (frames.length === 0) throw new Error("merge checkpoint holds a truncated frame.");
      const advanced = await this.#advance(field._id, build, root, frames, undefined);
      await this.#apply(field._id, build, advanced.pages, advanced.removed);
      await this.ctx.db.patch("builds", marker._id, {
        offset: marker.offset + at,
        groups: advanced.root.groups,
        values: advanced.root.values,
        count: advanced.root.count,
      });
    } catch (error) {
      if (!(error instanceof Finding)) throw error;
      console.error(`merge arena finding: ${error.message}`);
      await this.ctx.db.delete("builds", marker._id);
      return false;
    }
    await this.ctx.scheduler.runAfter(0, internal.protocol.arenaBuild, { fieldId: field._id });
    return false;
  }

  /**
   * One bounded step of collecting a field's dead arena pages: those of every build but the one
   * its current checkpoint names, the one a rebuild in flight writes, and the one a first fold
   * starts. At most `limit` rows a call; `isDone` once none remain.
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
    let deleted = 0;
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
