/**
 * The fold, view and diff of a container of any kind, over its chunks (build2.md §6, build3.md
 * §8). A fold step reads chunks through a {@link Chunks} reader, so a kind whose op reaches past
 * its own chunk (a mark across chunks, a list move, a tree's ancestor walk) reads them the same
 * way, each read counted against the slice. Text, rich text (`marks`, text with its marks), lists,
 * trees (an op on a tree's nodes, below) and keyed values (`keyed.ts`, each op on the chunk of the
 * names it touches, found through the container's directory) are built here; every other kind
 * refuses, so nothing passes as folded that was not. `crates/sequence/src/chunk/fold.rs` is the
 * same.
 *
 * A list's op finds its item through the id index (`items.ts`) and applies in commit order: the
 * last committed move stands, an op on an item the list does not hold is no work, and a set assigns
 * or unsets one key of the item, as a Convex patch does a field.
 *
 * A tree is a list whose id index entries hold each node's parent, so an ancestor walk reads index
 * chunks alone. The last committed move stands; a move under the
 * node itself or its subtree is no work, the node left where it stood, which at a commit-order fold
 * is never under it ({@link Cycle}). A drop retracts the subtree without walking it, so an op on a
 * node one of whose ancestors holds no entry, or a put under one, is no work ({@link Retracted}).
 */
import type { Value } from "convex/values";

import {
  type EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../../lib/error";
import { DocumentSize } from "../../lib/size";
import { type Kind, Schema } from "../schema";
import { Values } from "../values";
import { Chunk } from "./codec";
import { type Hung, Ids, Index, type Item, ItemId, type Kept, Node, type Then } from "./items";
import { type Identity, List } from "./list";
import { type Author, DICTIONARY, Element, type Inc, Key, type Run, Runs } from "./key";
import type { Tie } from "./tie";
import type { Edit } from "./edits";
import { Keyeds, type Plan } from "./keyed";
import type { Rank } from "./rank";
import { Directory } from "./shelves";
import { type Front, Slots } from "./slots";
import { KeyMap, KeyMaps, type Moved } from "./map";
import { type Frame, Marks, type Stretch } from "./marks";
import { type Counter, Mint } from "./mint";
import type { Op } from "./op";
import type { Entry, Router } from "./router";
import { Seats } from "./seats";
import { Scalars, Seg, type Span, Text } from "./text";
import { Tree } from "./tree";
import { Counts } from "./counts";
import { Valued } from "./valued";
import type { Values as MarkValues } from "./values";
import type {
  Cycle,
  Framed,
  Front as FrontRule,
  Retracted,
} from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Born, Holds, Last } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Diff,
  Nesting,
  Omitted,
  Opaque,
  Unwritten,
  Values as Plain,
} from "../../../../../docs/spec/fields/kinds.yaml";
import type { Paged, Started, Valued as Held } from "../../../../../docs/spec/fields/log.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Ahead, Once } from "../../../../../docs/spec/sync/peers.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";

export type Content = "text" | "marks" | "list" | "tree" | "keyed";

/** The kinds a declared map holds as containers of their own ({@link Nesting}). */
const CONTAINED = new Set<Kind["kind"]>(["text", "rich", "list", "tree"]);

const unbuilt = (content: Content): never => {
  throw new EmbeddedInvariantError(`sequence: the chunk fold does not fold ${content} yet`);
};

/** A container's place in its field: the declared keys from the field's root to it, none for the
 * root ({@link Nesting}). */
export type Address = readonly string[];

/** A container as it stands: its router, its chunks in router order (a text's may be a run of
 * them, the window a diff reads), a tree's index chunks, a keyed container's entry chunks in
 * directory order, and a rich text's value chunks in id order, every one its chunks name. */
export interface View {
  readonly router: Router;
  readonly chunks: readonly Chunk[];
  readonly ids: readonly Ids[];
  readonly slots: readonly Slots[];
  readonly values: readonly MarkValues[];
}

/** What a render and a diff read a field's containers through, each by its address. */
export interface Views {
  view(address: Address): View;
}

/** The ops a write authors on one container of its field. */
export interface Edited {
  readonly address: Address;
  readonly ops: readonly Op[];
}

/** What a fold reads a container's chunks through, a list's index chunks and a keyed
 * container's chunks. */
export interface Chunks {
  read(inc: Inc): Chunk;
  ids?(number: Inc): Ids;
  slots?(number: Inc): Slots;
  /** A rich text's value chunk. */
  values?(number: Inc): MarkValues;
}

const unindexed = (): never => {
  throw new EmbeddedInvariantError("sequence: a container with no id index");
};

const unkinded = (content: Content): never => {
  throw new EmbeddedInvariantError(`sequence: an op a ${content} container does not hold`);
};

const unkeyed = (): never => {
  throw new EmbeddedInvariantError(
    "sequence: an item's key that is not one key of the standing incarnations",
  );
};

const unnoded = (): never => {
  throw new EmbeddedInvariantError("sequence: a tree's index entry with no node");
};

const unread = (): never => {
  throw new EmbeddedInvariantError("sequence: a chunk the fold read");
};

/** A document an op read: a chunk, an index chunk, a map or a keyed chunk, each by its number. */
type Doc = `c${number}` | `i${number}` | `m${number}` | `s${number}`;

/** Where a fold writes a chunk again as new incarnations: past `bytes` or `chars` in two, past
 * `runs` runs or levels in one ({@link Paged}; k4fix.md, fix 2). */
export interface Bound {
  readonly bytes: number;
  readonly chars: number;
  readonly runs: number;
}

/** What a fold wrote: the chunks it touched as they now stand, the maps its re-keys made, and the
 * router after them. */
export interface Folded {
  readonly router: Router;
  readonly chunks: readonly Chunk[];
  readonly maps: readonly KeyMap[];
  readonly reads: number;
  readonly translated: number;
  /** Re-keys whose chunk passed the bound by its deepest key's levels alone. */
  readonly byLevels: number;
  /** The router entries its re-keys seated again. */
  readonly seated: number;
  /** The segments its deletes and marks walked. */
  readonly walked: number;
  /** A list's id index after it, the index chunks it wrote and the splits that made some. */
  readonly index: Index;
  readonly ids: readonly Ids[];
  readonly splits: number;
  /** The documents each list op read, summed: the router, and every chunk, index chunk and map
   * it reached; and the index chunks, chunks and maps among them. */
  readonly documents: number;
  readonly parts: readonly [number, number, number];
  /** A tree's moves left where the node stood because its new parent stands under it, and the
   * nodes its ancestor walks climbed. */
  readonly cycles: number;
  readonly climbed: number;
  /** A keyed container's directory after it, and the chunks it wrote. */
  readonly directory: Directory;
  readonly slots: readonly Slots[];
  /** A rich text's value directory after it, its ids given, the value chunks its ops entered
   * values in, and the chunks naming each id it wrote less those it read, which
   * {@link Valued.apply} adds to the value chunks ({@link Held}). */
  readonly valued: Valued;
  readonly values: readonly MarkValues[];
  readonly counts: Counts;
  /** The bytes of each document it wrote that its bound check encoded, by number, which a store
   * writes as they are rather than encoding again. */
  readonly encoded: ReadonlyMap<Inc, Uint8Array>;
  /** The chars and items its ahead ops kept for an insert or a put not folded yet, and those its
   * inserts and puts met ({@link Ahead}). */
  readonly kept: number;
  readonly met: number;
}

/** What a record of a list, tree or keyed container touched, as it stood before, and what the
 * fold held before it, so a record put back (past {@link Depth}, refused by another container of
 * its write, or stopped at a document its reader had not read) leaves the fold as it was. */
interface Journal {
  readonly chunks: Map<Inc, Chunk>;
  readonly ids: Map<Inc, Ids>;
  readonly slots: Map<Inc, Slots>;
  readonly changed: Inc[];
  readonly restocked: Inc[];
  readonly touched: number;
  readonly shelved: number;
  readonly filed: number;
  readonly counts: readonly number[];
  readonly kept: number;
  readonly met: number;
}

/** An author's next incarnation, which a fold's re-keys advance. */
export interface Next {
  inc: Inc;
}

const incOf = (run: Run): Inc => {
  const first = run[0];
  if (first?.kind !== "inc")
    throw new EmbeddedInvariantError("sequence: a key with no incarnation");
  return first.inc;
};

const slice = (marks: Marks, lo: number, hi: number): Marks => {
  const out: Stretch[] = [];
  for (const stretch of marks.stretches) {
    const start = Math.max(stretch.start, lo);
    const end = Math.min(stretch.start + stretch.len, hi);
    if (start < end)
      out.push({ start: start - lo, len: end - start, key: stretch.key, id: stretch.id });
  }
  return new Marks(out);
};

/** A chunk written again as `parts` runs of new incarnations, offsets 0 to n - 1 each, and the map
 * of its old keys. Its marks are positional, so a two-part re-key cuts them where the text is
 * cut. Its ahead spans go through the map as any stale key does, each piece kept in the part the
 * map names, so the insert that comes later meets them at the key it is translated to
 * ({@link Ahead}). */
const rekey = (
  chunk: Chunk,
  parts: number,
  next: Next,
  version: number,
  router: Router,
): [Chunk[], KeyMap] => {
  const total = chunk.text.chars;
  const cut = parts === 2 ? Math.floor(total / 2) : total;
  const incs: Inc[] = [];
  for (let at = 0; at < parts; at++) {
    next.inc += 1;
    incs.push(next.inc);
  }
  const texts = incs.map(() => "");
  const lens = incs.map(() => 0);
  const entries: Moved[] = [];
  let done = 0;
  for (const seg of chunk.text.segs) {
    let from = 0;
    while (from < seg.len) {
      const part = done >= cut ? 1 : 0;
      const n = part === 0 ? Math.min(seg.len - from, cut - done) : seg.len - from;
      const inc = incs[part];
      if (inc === undefined) throw new EmbeddedInvariantError("sequence: a re-key's part");
      entries.push({
        run: seg.run,
        off: seg.off + from,
        len: n,
        inc,
        to: part === 0 ? done : done - cut,
      });
      texts[part] += seg.part(from, from + n).text;
      lens[part] = (lens[part] ?? 0) + n;
      from += n;
      done += n;
    }
  }
  const made = incs.map((inc, index) => {
    const text = texts[index] ?? "";
    const len = lens[index] ?? 0;
    const segs = len === 0 ? [] : [new Seg([Element.inc(inc)], 0, len, text)];
    const lo = index === 0 ? 0 : cut;
    const hi = index === 0 ? cut : total;
    const items = chunk.items;
    if (items !== undefined && hi > items.length)
      throw new EmbeddedInvariantError("sequence: a re-keyed chunk's items as many as its keys");
    return new Chunk(inc, new Text(segs), slice(chunk.marks, lo, hi), items?.slice(lo, hi));
  });
  const map = new KeyMap(chunk.inc, version, entries);
  for (const seg of chunk.ahead.segs)
    for (const piece of map.moved({ run: seg.run, off: seg.off, len: seg.len })) {
      const inc = incOf(piece.run);
      const to = made.find((each) => each.inc === inc) ?? unpart();
      to.keep(router, new Seg(piece.run, piece.off, piece.len, ""));
    }
  return [made, map];
};

/** How many of `sorted`, in id order, sort before `id`. */
const below = (sorted: readonly { readonly id: ItemId }[], id: ItemId): number => {
  let [lo, hi] = [0, sorted.length];
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if ((sorted[mid]?.id.order(id) ?? 0) < 0) lo = mid + 1;
    else hi = mid;
  }
  return lo;
};

const unpart = (): never => {
  throw new EmbeddedInvariantError("sequence: a re-key's part");
};

export class Fold {
  /** {@link Paged} */
  static readonly RUNS = 256;

  readonly #held = new Map<Inc, Chunk>();
  #touched: Inc[] = [];
  readonly #translated = new Set<Inc>();
  #reads = 0;
  #walked = 0;
  readonly #ids = new Map<Inc, Ids>();
  #shelved: Inc[] = [];
  /** The index chunks an op or a re-key changed: the only ones the fold writes again. */
  readonly #changed = new Set<Inc>();
  #documents = 0;
  readonly #parts: [number, number, number] = [0, 0, 0];
  #journal: Journal | undefined;
  /** The last record's journal, until the next record or the finish. */
  #last: Journal | undefined;
  #cycles = 0;
  #climbed = 0;
  /** The tree's nodes this record's climbs found standing, each with every node above it, by
   * name (flat-tree.md §2.4): a climb stops at one, so a record's ops cost the ancestors it reads
   * once, not once an op. A prune empties it, and so does the next record, whose reads its own
   * climbs trace. */
  readonly #owned = new Set<string>();
  /** A keyed container's chunks the fold read, in the order it read them, and those an op
   * changed. */
  readonly #slots = new Map<Inc, Slots>();
  #filed: Inc[] = [];
  readonly #restocked = new Set<Inc>();
  readonly #keyeds: Keyeds;
  /** A list's or tree's items' declared keys, whose ops name the item ({@link Holds}). */
  readonly #declared: Keyeds | undefined;
  /** What {@link Fold.view} read that no op has: a later op takes it from here, never read twice,
   * and the fold writes it again only once an op has. */
  readonly #seen = new Map<Inc, Chunk>();
  readonly #seenIds = new Map<Inc, Ids>();
  readonly #seenSlots = new Map<Inc, Slots>();
  /** The value chunks a rich text's ops entered values in and those {@link Fold.view} read, and
   * the ids its chunks name counted as the fold reads and writes them, with the ids its ops
   * gave. */
  readonly #heldValues = new Map<Inc, MarkValues>();
  readonly #seenValues = new Map<Inc, MarkValues>();
  #named = new Counts();
  #kept = 0;
  #met = 0;
  /** The rank of the record folding, none for an unframed one, and the place of the op folding
   * among its ops ({@link Framed}). */
  #rank: Rank | undefined;
  #op = 0;
  /** Each principal whose floors the chunks this fold writes drop at or below its front, and that
   * front ({@link FrontRule}). */
  #fronts: readonly Front[] = [];
  #marked = false;

  /** `index`: a list's id index, through which its ops find their items. `directory` and `kind`: a
   * keyed container's, through which its ops find their entries. `valued`: a rich text's value
   * directory, through which its values are found. */
  constructor(
    readonly content: Content,
    readonly router: Router,
    readonly maps: KeyMaps,
    readonly reader: Chunks,
    readonly index: Index = new Index(),
    readonly directory: Directory = new Directory(),
    readonly kind: Kind = { kind: "cell" },
    readonly valued: Valued = new Valued(),
  ) {
    this.#keyeds = new Keyeds(kind);
    this.#declared =
      kind.kind === "list" || kind.kind === "tree" ? new Keyeds(kind.item) : undefined;
  }

  /** The records folded next are framed at `rank`, none for unframed ones: their keyed resets
   * stand in session order among the same principal's ({@link Framed}). */
  ranked(rank: Rank | undefined): void {
    this.#rank = rank;
  }

  /** The keyed chunks this fold writes drop each principal's floors stamped at or below its
   * front in `fronts` ({@link FrontRule}). */
  collect(fronts: readonly Front[]): void {
    this.#fronts = fronts;
  }

  /** Whether a framed op of the last record met a keyed chunk its own principal's mark there at or
   * past its stamp: the deployment refuses the record ({@link FrontRule}). */
  get marked(): boolean {
    return this.#marked;
  }

  /** A chunk of the container, read once a fold. */
  chunk(inc: Inc): Chunk {
    let held = this.#held.get(inc);
    if (held === undefined) {
      this.router.rank(inc);
      held = this.#seen.get(inc);
      if (held === undefined) {
        held = this.reader.read(inc);
        this.#reads += 1;
      } else this.#seen.delete(inc);
      if (this.content === "marks") this.#named.count(held, -1);
      this.#held.set(inc, held);
      this.#touched.push(inc);
    }
    const journal = this.#journal;
    if (journal !== undefined && !journal.chunks.has(inc)) journal.chunks.set(inc, held.clone());
    return held;
  }

  /** Whether an op of this fold has reached chunk `inc`: one it holds may differ from its
   * document as stored. */
  holds(inc: Inc): boolean {
    return this.#held.has(inc);
  }

  /** The key `id`'s item stands at in the standing incarnations and its node, read through the
   * index, none when the container holds no entry of it. Reads no chunk. */
  placed(id: ItemId): { readonly key: Span; readonly node: Node | undefined } | undefined {
    const number = this.index.find(id);
    let ids = this.#ids.get(number) ?? this.#seenIds.get(number);
    if (ids === undefined) {
      ids = this.reader.ids?.(number) ?? unindexed();
      this.#reads += 1;
      this.#seenIds.set(number, ids);
    }
    const entry = ids.get(id);
    if (entry === undefined) return undefined;
    const pieces = this.maps.current(
      { run: entry.run, off: entry.off, len: 1 },
      Number.MAX_SAFE_INTEGER,
      new Set(),
    );
    const key = pieces[0];
    if (key === undefined || pieces.length !== 1) return unkeyed();
    return { key, node: entry.node };
  }

  /** The container as the fold holds it now, before {@link Fold.finish}: its router, its chunks
   * in router order, a tree's index chunks and a keyed container's chunks in directory order,
   * each the fold's own copy where an op has reached it, a tree's record past {@link Depth} put
   * back. Each chunk is read once a fold; a view's objects are the fold's and are not written
   * through. */
  view(): View {
    const chunks = this.router.entries.map((entry) => {
      const held = this.#held.get(entry.inc) ?? this.#seen.get(entry.inc);
      if (held !== undefined) return held;
      const read = this.reader.read(entry.inc);
      this.#reads += 1;
      this.#seen.set(entry.inc, read);
      return read;
    });
    const indexed = this.content === "list" || this.content === "tree";
    const ids = (indexed ? this.index.shelves : []).map((shelf) => {
      const held = this.#ids.get(shelf.number) ?? this.#seenIds.get(shelf.number);
      if (held !== undefined) return held;
      const read = this.reader.ids?.(shelf.number) ?? unindexed();
      this.#reads += 1;
      this.#seenIds.set(shelf.number, read);
      return read;
    });
    const slots = (this.content === "keyed" ? this.directory.shelves : []).map((shelf) => {
      const held = this.#slots.get(shelf.number) ?? this.#seenSlots.get(shelf.number);
      if (held !== undefined) return held;
      const read = this.reader.slots?.(shelf.number) ?? unindexed();
      this.#reads += 1;
      this.#seenSlots.set(shelf.number, read);
      return read;
    });
    const values = (this.content === "marks" ? this.valued.shelves : []).map((shelf) => {
      const held = this.#heldValues.get(shelf.number) ?? this.#seenValues.get(shelf.number);
      if (held !== undefined) return held;
      const read = this.reader.values?.(shelf.number) ?? unindexed();
      this.#reads += 1;
      this.#seenValues.set(shelf.number, read);
      return read;
    });
    return { router: this.router, chunks, ids, slots, values };
  }

  /** The value `id` names, its value chunk's ({@link Held}). */
  named(id: number): Value {
    const number = this.valued.find(id) ?? unindexed();
    let values = this.#heldValues.get(number) ?? this.#seenValues.get(number);
    if (values === undefined) {
      values = this.reader.values?.(number) ?? unindexed();
      this.#reads += 1;
      this.#seenValues.set(number, values);
    }
    return Valued.lookup([values], id);
  }

  /** The id a mark op paints `value` under `key` by over `pieces`: that of the first stretch of
   * the key a piece touches or covers whose value spells the same, by piece and then start, so
   * chars typed inside a mark name its value once; else a new one ({@link Held}). */
  #painted(key: string, value: Value, pieces: readonly Span[]): number {
    const wanted = Values.encode(value);
    for (const piece of pieces)
      for (const id of this.chunk(incOf(piece.run)).touching(this.router, piece, key))
        if (Values.bytes(Values.encode(this.named(id)), wanted) === 0) return id;
    return this.#give(value);
  }

  /** An id for `value`, a mark op's, entered in the last value chunk with no chunk naming it
   * yet ({@link Held}). */
  #give(value: Value): number {
    const number = this.valued.shelves[this.valued.shelves.length - 1]?.number ?? unindexed();
    let values = this.#heldValues.get(number);
    if (values === undefined) {
      values = this.#seenValues.get(number);
      this.#seenValues.delete(number);
      if (values === undefined) {
        values = this.reader.values?.(number) ?? unindexed();
        this.#reads += 1;
      }
      this.#heldValues.set(number, values);
    }
    const id = this.valued.give(values.last);
    values.entries.push({ id, refs: 0, value });
    this.#named.given.add(id);
    this.#named.counts.set(id, this.#named.counts.get(id) ?? 0);
    return id;
  }

  /** Chunk `inc` held as `S` left it, its ids counted as `stored`, its bytes as stored, names
   * them. */
  stand(inc: Inc, stored: Chunk): void {
    const held = this.holds(inc);
    const chunk = this.chunk(inc);
    if (held || this.content !== "marks") return;
    this.#named.count(chunk, 1);
    this.#named.count(stored, -1);
  }

  /** The value chunks a finish reads: those of each id whose entry it changes. */
  get reached(): Inc[] {
    return this.valued.reached(this.#named);
  }

  /** A span of a record by a call whose table `names` gives each place its index, in the keys of
   * the standing incarnations. */
  current(span: Span, names: readonly number[]): Span[] {
    return this.maps.current(
      { run: Runs.resolve(span.run, names), off: span.off, len: span.len },
      Number.MAX_SAFE_INTEGER,
      this.#translated,
    );
  }

  /** One record by a call whose table `names` gives each place its index, in commit order. */
  record(ops: readonly Op[], names: readonly number[]): EmbeddedInadmissibleError | undefined {
    this.#last = undefined;
    this.#marked = false;
    this.#owned.clear();
    if (this.content === "text" || this.content === "marks") {
      for (const op of ops) this.step(op, names);
      return undefined;
    }
    this.#op = 0;
    const journal: Journal = {
      chunks: new Map(),
      ids: new Map(),
      slots: new Map(),
      changed: [],
      restocked: [],
      touched: this.#touched.length,
      shelved: this.#shelved.length,
      filed: this.#filed.length,
      counts: this.#counts,
      kept: this.#kept,
      met: this.#met,
    };
    this.#journal = journal;
    try {
      for (const [at, op] of ops.entries()) {
        this.#op = at;
        this.step(op, names);
      }
    } catch (error) {
      this.#revert(journal);
      throw error;
    } finally {
      this.#journal = undefined;
    }
    this.#last = journal;
    return undefined;
  }

  /** The last record of a list, tree or keyed container put back, as when another container of
   * its write refused it. */
  revert(): void {
    const last = this.#last;
    this.#last = undefined;
    if (last === undefined)
      throw new EmbeddedInvariantError(
        "sequence: a record put back that the fold holds no journal of",
      );
    this.#revert(last);
  }

  get #counts(): readonly number[] {
    return [this.#walked, this.#documents, ...this.#parts, this.#cycles, this.#climbed];
  }

  /** Each document `journal` holds as it stood before its record, in place; the documents its
   * record read first held again as read and unwritten; and its counts undone. */
  #revert(journal: Journal): void {
    for (const [inc, was] of journal.chunks) {
      const held = this.#held.get(inc) ?? unread();
      held.text = was.text;
      held.marks = was.marks;
      held.items = was.items;
    }
    for (const [number, was] of journal.ids) {
      const ids = this.#ids.get(number) ?? unread();
      ids.entries = was.entries;
      ids.kept = was.kept;
      ids.sets = was.sets;
    }
    for (const [number, was] of journal.slots)
      (this.#slots.get(number) ?? unread()).entries = was.entries;
    for (const number of journal.changed) this.#changed.delete(number);
    for (const number of journal.restocked) this.#restocked.delete(number);
    this.#kept = journal.kept;
    this.#met = journal.met;
    for (const inc of this.#touched.splice(journal.touched)) {
      this.#seen.set(inc, this.#held.get(inc) ?? unread());
      this.#held.delete(inc);
    }
    for (const number of this.#shelved.splice(journal.shelved)) {
      this.#seenIds.set(number, this.#ids.get(number) ?? unread());
      this.#ids.delete(number);
    }
    for (const number of this.#filed.splice(journal.filed)) {
      this.#seenSlots.set(number, this.#slots.get(number) ?? unread());
      this.#slots.delete(number);
    }
    const [walked, documents, ids, chunks, maps, cycles, climbed] = journal.counts;
    this.#walked = walked ?? 0;
    this.#documents = documents ?? 0;
    this.#parts[0] = ids ?? 0;
    this.#parts[1] = chunks ?? 0;
    this.#parts[2] = maps ?? 0;
    this.#cycles = cycles ?? 0;
    this.#climbed = climbed ?? 0;
  }

  /** A keyed chunk an op changed, which the fold writes again. */
  #stocked(number: Inc): void {
    if (this.#restocked.has(number)) return;
    this.#restocked.add(number);
    this.#journal?.restocked.push(number);
  }

  /** One op of a record by a call whose table `names` gives each place its index, in commit order. */
  step(op: Op, names: readonly number[]): void {
    if (this.content === "list") {
      this.#list(op, names);
      return;
    }
    if (this.content === "keyed") {
      this.#keyed(op);
      return;
    }
    if (this.content === "tree") {
      this.#node(op, names);
      return;
    }
    if (this.content !== "text" && this.content !== "marks") unbuilt(this.content);
    switch (op.kind) {
      case "insert": {
        let rest = op.text;
        for (const span of op.spans) {
          const cut = Scalars.unit(rest, span.len);
          let from = rest.slice(0, cut);
          rest = rest.slice(cut);
          for (const piece of this.current(span, names)) {
            const at = Scalars.unit(from, piece.len);
            const part = from.slice(0, at);
            from = from.slice(at);
            const chunk = this.chunk(incOf(piece.run));
            const ahead = chunk.ahead.chars;
            chunk.place(this.router, Seg.of(piece.run, piece.off, part));
            this.#met += ahead - chunk.ahead.chars;
          }
        }
        return;
      }
      case "delete":
        for (const span of op.spans)
          for (const piece of this.current(span, names))
            this.#walked += this.chunk(incOf(piece.run)).strike(this.router, piece);
        return;
      case "mark": {
        if (this.content !== "marks")
          throw new EmbeddedInvariantError("sequence: a mark on a container that holds no marks");
        const pieces = op.spans.flatMap((span) => this.current(span, names));
        const id = op.value === undefined ? undefined : this.#painted(op.key, op.value, pieces);
        for (const piece of pieces)
          this.#walked += this.chunk(incOf(piece.run)).paint(this.router, piece, op.key, id);
        return;
      }
      case "ahead": {
        if (op.op.kind !== "delete") return unkinded(this.content);
        for (const span of op.op.spans) {
          const named = Runs.author(Runs.resolve(span.run, names));
          for (const piece of this.current(span, names)) {
            const chunk = this.chunk(incOf(piece.run));
            const author = Runs.author(piece.run);
            // A piece the maps gave a re-key's own run was held at that re-key.
            if (named === undefined || author === undefined || author.order(named) !== 0) {
              this.#walked += chunk.strike(this.router, piece);
              continue;
            }
            const [walked, kept] = chunk.defer(this.router, piece);
            this.#walked += walked;
            this.#kept += kept;
          }
        }
        return;
      }
      case "put":
      case "drop":
      case "move":
      case "set":
      case "nest":
      case "hang":
      case "keyed":
        unkinded(this.content);
    }
  }

  /** One keyed op in commit order, a framed one where its rank stands over the floors it meets
   * ({@link Framed}). */
  #keyed(op: Op): void {
    if (op.kind !== "keyed" || op.item !== undefined) return unkinded(this.content);
    const plan = this.#keyeds.plan(op.path, op.edit);
    const rank = this.#rank?.at(this.#op);
    const docs = new Set<Doc>();
    if (rank === undefined || this.#admitted(plan, rank, docs)) this.#act(plan, rank, docs);
    this.#tally(docs);
  }

  /** Whether an op of `rank` stands over every floor its plan meets: a strip's above each name it
   * reaches, and the one at the name it writes. */
  #admitted(plan: Plan, rank: Rank, docs: Set<Doc>): boolean {
    for (const name of plan.heads) {
      const slots = this.#file(name, docs)[1];
      if (slots.mark(rank.principal) >= rank.stamp) this.#marked = true;
      const slot = slots.slot(name);
      if (slot?.strip === true && !rank.admits(slot.floor)) return false;
    }
    const act = plan.act;
    if (act.kind === "none") return true;
    const slots = this.#file(act.name, docs)[1];
    if (slots.mark(rank.principal) >= rank.stamp) this.#marked = true;
    return rank.admits(slots.slot(act.name)?.floor);
  }

  #act(plan: Plan, rank: Rank | undefined, docs: Set<Doc>): void {
    for (const name of plan.heads) {
      const [number, slots] = this.#file(name, docs);
      if (slots.get(name) === undefined && slots.reach(name, null)) this.#stocked(number);
    }
    const act = plan.act;
    switch (act.kind) {
      case "put": {
        const [number, slots] = this.#file(act.name, docs);
        if (slots.put(act.name, act.value, rank)) this.#stocked(number);
        break;
      }
      case "sum": {
        const [number, slots] = this.#file(act.name, docs);
        const entry = slots.get(act.name);
        const held = entry === undefined ? 0n : entry;
        const sum = typeof held === "bigint" ? held + BigInt(act.difference) : undefined;
        if (sum === undefined || BigInt.asIntN(64, sum) !== sum)
          throw new EmbeddedInvariantError(
            "sequence: a count's entry that is not an integer sum within 64 bits",
          );
        if (slots.sum(act.name, sum)) this.#stocked(number);
        break;
      }
      case "take": {
        const [number, slots] = this.#file(act.name, docs);
        if (slots.take(act.name, rank)) this.#stocked(number);
        break;
      }
      case "strip":
        this.#strip(act.name, rank, docs);
        break;
      case "none":
    }
  }

  /** Every entry under `prefix` taken out, but one a later framed reset of the same principal
   * left at it or at a name above it ({@link Framed}); a framed strip marks `prefix` with its rank,
   * which covers every name under it, and keeps the head it held while entries stand under it. */
  #strip(prefix: Uint8Array, rank: Rank | undefined, docs: Set<Doc>): void {
    const first = this.directory.find(prefix);
    const head = this.#slotted(first, docs).get(prefix);
    let standing = 0;
    const above: Uint8Array[] = [];
    let number: Inc | undefined = first;
    while (number !== undefined) {
      const [taken, left] = this.#slotted(number, docs).strip(prefix, rank, above);
      if (taken > 0) this.#stocked(number);
      standing += left;
      number = this.directory.after(number, prefix);
    }
    if (rank === undefined) return;
    const kept = standing > 0 ? head : undefined;
    if (this.#slotted(first, docs).marked(prefix, rank, true, kept)) this.#stocked(first);
  }

  /** The chunk that holds `name`, read once a fold. */
  #file(name: Uint8Array, docs: Set<Doc>): [Inc, Slots] {
    const number = this.directory.find(name);
    return [number, this.#slotted(number, docs)];
  }

  #slotted(number: Inc, docs: Set<Doc>): Slots {
    docs.add(`s${number}`);
    let slots = this.#slots.get(number);
    if (slots === undefined) {
      slots = this.#seenSlots.get(number);
      if (slots === undefined) {
        slots = this.reader.slots?.(number) ?? unindexed();
        this.#reads += 1;
      } else this.#seenSlots.delete(number);
      this.#slots.set(number, slots);
      this.#filed.push(number);
    }
    const journal = this.#journal;
    if (journal !== undefined && !journal.slots.has(number))
      journal.slots.set(number, slots.clone());
    return slots;
  }

  /** Every keyed chunk an op changed, one past `bound`'s bytes split in two by name, new numbers
   * counted from `next`; answers them and the splits. */
  #restock(
    bound: Bound,
    next: Next,
    version: number,
    encoded: Map<Inc, Uint8Array>,
  ): [Slots[], number] {
    const queue = this.#filed.filter((number) => this.#restocked.has(number));
    this.#filed = [];
    const out: Slots[] = [];
    let splits = 0;
    const seats = new Seats<Uint8Array>();
    for (let number = queue.pop(); number !== undefined; number = queue.pop()) {
      const slots = this.#slots.get(number);
      if (slots === undefined) continue;
      this.#slots.delete(number);
      slots.collect(this.#fronts);
      const bytes = slots.entries.length >= 2 ? slots.encode() : undefined;
      if (bytes !== undefined && bytes.length > bound.bytes) {
        const half = slots.entries.splice(Math.floor(slots.entries.length / 2));
        const first = Slots.least(
          slots.entries[slots.entries.length - 1]?.name ?? unread(),
          half[0]?.name ?? unread(),
        );
        next.inc += 1;
        seats.split(number, { number: next.inc, first, version, entries: 0 });
        splits += 1;
        queue.push(number, next.inc);
        this.#slots.set(next.inc, new Slots(next.inc, half, [...slots.marks]));
        this.#slots.set(number, slots);
        continue;
      }
      const shelf = seats.shelf(this.directory, number);
      shelf.version = version;
      shelf.entries = slots.entries.length;
      if (bytes !== undefined) encoded.set(number, bytes);
      out.push(slots);
    }
    this.directory.seat(seats);
    return [out, splits];
  }

  /** What an ahead drop or move keeps of an item the container does not hold, in the index chunk
   * its id routes to: a drop kept already stands over a move, a later move replaces one whose
   * rank it stands past ({@link Last}). */
  #keep(id: ItemId, then: Then, docs: Set<Doc>): void {
    const rank = then.kind === "move" ? this.#rank?.at(this.#op) : undefined;
    const ids = this.#entry(id, docs);
    const had = ids.awaits(id);
    if (had?.after.kind === "drop") return;
    if (had !== undefined && rank !== undefined && !rank.admits(had.rank)) return;
    const kept =
      had !== undefined && !(rank !== undefined && rank.moves(had.rank)) ? had.rank : rank;
    ids.keep(kept === undefined ? { id, after: then } : { id, after: then, rank: kept });
    if (had === undefined) this.#kept += 1;
  }

  /** An ahead move of an item the container does not hold, kept at the key `span` names now,
   * under `parent` for a tree's. */
  #keepMove(id: ItemId, span: Span, parent: Hung, names: readonly number[], docs: Set<Doc>): void {
    const pieces = this.#translate(span, names, docs);
    const to = pieces[0];
    if (to === undefined || pieces.length !== 1) return unkeyed();
    this.#keep(id, { kind: "move", run: to.run, off: to.off, parent }, docs);
  }

  /** A span of a record by a call whose table `names` gives each place its index in the standing
   * keys, each map it went through named in `docs`. */
  #translate(span: Span, names: readonly number[], docs: Set<Doc>): Span[] {
    const read = new Set<Inc>();
    const pieces = this.maps.current(
      { run: Runs.resolve(span.run, names), off: span.off, len: span.len },
      Number.MAX_SAFE_INTEGER,
      read,
    );
    for (const inc of read) {
      docs.add(`m${inc}`);
      this.#translated.add(inc);
    }
    return pieces;
  }

  /** The index chunk that holds `id`'s entry, read once a fold, marked to be written again. */
  #entry(id: ItemId, docs: Set<Doc>): Ids {
    const number = this.index.find(id);
    if (!this.#changed.has(number)) {
      this.#changed.add(number);
      this.#journal?.changed.push(number);
    }
    return this.#shelf(id, docs);
  }

  #shelf(id: ItemId, docs: Set<Doc>): Ids {
    const number = this.index.find(id);
    docs.add(`i${number}`);
    let ids = this.#ids.get(number);
    if (ids === undefined) {
      ids = this.#seenIds.get(number);
      if (ids === undefined) {
        ids = this.reader.ids?.(number) ?? unindexed();
        this.#reads += 1;
      } else this.#seenIds.delete(number);
      this.#ids.set(number, ids);
      this.#shelved.push(number);
    }
    const journal = this.#journal;
    if (journal !== undefined && !journal.ids.has(number)) journal.ids.set(number, ids.clone());
    return ids;
  }

  /** The key `id`'s item stands at, its chunk read; none when the list does not hold it. An entry
   * a re-key left behind is written again at the key it translated to, so no op translates it
   * twice. */
  #locate(id: ItemId, docs: Set<Doc>): Span | undefined {
    const placed = this.#shelf(id, docs).get(id);
    if (placed === undefined) return undefined;
    const pieces = this.#translate({ run: placed.run, off: placed.off, len: 1 }, [], docs);
    const key = pieces[0];
    if (key === undefined || pieces.length !== 1) return unkeyed();
    if (!Runs.equal(key.run, placed.run) || key.off !== placed.off)
      this.#entry(id, docs).set({ ...placed, run: key.run, off: key.off });
    const inc = incOf(key.run);
    docs.add(`c${inc}`);
    this.chunk(inc);
    return key;
  }

  /** A list's move: the item to the one key `span` names, when the list holds it, no item stands
   * there and the move's rank stands past the item's floor ({@link Last}); its entry keeps its
   * node. Answers whether it moved. The key is translated only for an item the list holds, so a
   * move of one another writer dropped reads no map. */
  #moved(id: ItemId, span: Span, names: readonly number[], docs: Set<Doc>): boolean {
    const rank = this.#rank?.at(this.#op);
    const key = this.#locate(id, docs);
    if (key === undefined) return false;
    const floor = this.#entry(id, docs).get(id)?.floor;
    if (rank !== undefined && !rank.admits(floor)) return false;
    const pieces = this.#translate(span, names, docs);
    const to = pieces[0];
    if (to === undefined || pieces.length !== 1) return unkeyed();
    const into = incOf(to.run);
    docs.add(`c${into}`);
    const target = this.chunk(into);
    if (target.text.held(this.router, to).pieces.length > 0) return false;
    const item = (this.#held.get(incOf(key.run)) ?? unread()).take(this.router, key);
    if (item === undefined) return false;
    target.put(this.router, new Seg(to.run, to.off, 1, ""), [item]);
    const ids = this.#entry(id, docs);
    const moved = rank !== undefined && rank.moves(floor) ? rank : floor;
    const node = ids.get(id)?.node;
    ids.set(
      moved === undefined
        ? { id, run: to.run, off: to.off, node }
        : { id, run: to.run, off: to.off, node, floor: moved },
    );
    return true;
  }

  /** Items at the keys `spans` name, one an item, each entry holding a copy of `node`: the ids
   * placed, none where an item stands already, wherever a later move took it ({@link Once}). An item an ahead drop named is not placed, and one
   * an ahead move named is placed where {@link Fold.#arrive} finds; either way what was kept is
   * met ({@link Ahead}). */
  #put(
    spans: readonly Span[],
    items: readonly Item[],
    names: readonly number[],
    node: Node | undefined,
    docs: Set<Doc>,
  ): ItemId[] {
    const out: ItemId[] = [];
    let next = 0;
    for (const span of spans)
      for (const piece of this.#translate(span, names, docs)) {
        let batch: Item[] = [];
        let start = 0;
        for (let at = 0; at < piece.len; at++) {
          const given = items[next++];
          if (given === undefined)
            throw new EmbeddedInvariantError("sequence: a put's items as many as its keys");
          const item = { id: given.id.resolved(names), value: given.value };
          const entries = this.#shelf(item.id, docs);
          const stands = entries.get(item.id) !== undefined;
          const kept: Kept | undefined = stands ? undefined : entries.awaits(item.id);
          if (!stands && kept === undefined) {
            batch.push(item);
            continue;
          }
          this.#seat(piece.run, piece.off + start, batch, node, docs, out);
          batch = [];
          start = at + 1;
          if (kept === undefined) continue;
          this.#met += 1;
          if (kept.after.kind === "move") {
            this.#entry(kept.id, docs).met(kept.id);
            this.#arrive(item, kept.after, [piece.run, piece.off + at], node, docs, out);
            const ids = this.#entry(kept.id, docs);
            const placed = ids.get(kept.id);
            if (placed !== undefined) {
              const { id, run, off, node: hung } = placed;
              ids.set(
                kept.rank === undefined
                  ? { id, run, off, node: hung }
                  : { id, run, off, node: hung, floor: kept.rank },
              );
            }
          }
        }
        this.#seat(piece.run, piece.off + start, batch, node, docs, out);
      }
    return out;
  }

  /** `items` at consecutive keys of `run` from `off`, in the parts {@link Text.cut} makes, each
   * entry holding a copy of `node`; none where an item stands already. Answers whether it placed
   * any. */
  #seat(
    run: Run,
    off: number,
    items: readonly Item[],
    node: Node | undefined,
    docs: Set<Doc>,
    out: ItemId[],
  ): boolean {
    if (items.length === 0) return false;
    const inc = incOf(run);
    docs.add(`c${inc}`);
    const chunk = this.chunk(inc);
    let rest: Seg | undefined = new Seg(run, off, items.length, "");
    let taken = 0;
    let any = false;
    while (rest !== undefined) {
      const whole: Seg = rest;
      const cut = chunk.text.cut(this.router, whole);
      rest = cut < whole.len ? whole.part(cut, whole.len) : undefined;
      const keys = cut < whole.len ? whole.part(0, cut) : whole;
      const group = items.slice(taken, taken + keys.len);
      taken += keys.len;
      const from = keys.off;
      if (!chunk.put(this.router, keys, group)) continue;
      any = true;
      group.forEach((item, at) => {
        out.push(item.id);
        this.#entry(item.id, docs).set({ id: item.id, run, off: from + at, node: node?.clone() });
      });
    }
    return any;
  }

  /** An item whose put folds after an ahead move of it: at the key the move named, translated
   * through the re-keys since, under the parent it named, where no item stands there and that
   * parent stands; else at `home`, the key its put names. */
  #arrive(
    item: Item,
    then: Extract<Then, { kind: "move" }>,
    home: readonly [Run, number],
    node: Node | undefined,
    docs: Set<Doc>,
    out: ItemId[],
  ): void {
    const pieces = this.#translate({ run: then.run, off: then.off, len: 1 }, [], docs);
    const key = pieces[0];
    if (key === undefined || pieces.length !== 1) return unkeyed();
    const stands = then.parent.kind !== "under" || this.#standing(then.parent.id, docs);
    const into = incOf(key.run);
    docs.add(`c${into}`);
    const free = this.chunk(into).text.held(this.router, key).pieces.length === 0;
    if (!(stands && free)) {
      this.#seat(home[0], home[1], [item], node, docs, out);
      return;
    }
    const hung =
      then.parent.kind === "list" || node === undefined
        ? node
        : new Node(then.parent.kind === "under" ? then.parent.id : undefined);
    this.#seat(key.run, key.off, [item], hung, docs, out);
  }

  #list(op: Op, names: readonly number[]): void {
    const docs = new Set<Doc>();
    switch (op.kind) {
      case "put":
        this.#put(op.spans, op.items, names, undefined, docs);
        break;
      case "drop": {
        const id = op.id.resolved(names);
        const key = this.#locate(id, docs);
        if (key !== undefined) {
          (this.#held.get(incOf(key.run)) ?? unread()).take(this.router, key);
          this.#entry(id, docs).remove(id);
        }
        break;
      }
      case "move": {
        const [span, ...rest] = op.spans;
        if (span === undefined || rest.length > 0) return unkeyed();
        this.#moved(op.id.resolved(names), span, names, docs);
        break;
      }
      case "set":
        this.#assigned(op.id.resolved(names), op.key, op.value, docs);
        break;
      case "keyed":
        if (op.item === undefined) return unkinded(this.content);
        this.#within(op.item.resolved(names), op.path, op.edit, docs);
        break;
      case "ahead": {
        const inner = op.op;
        if (inner.kind === "drop") {
          const id = inner.id.resolved(names);
          const key = this.#locate(id, docs);
          if (key === undefined) this.#keep(id, { kind: "drop" }, docs);
          else {
            (this.#held.get(incOf(key.run)) ?? unread()).take(this.router, key);
            this.#entry(id, docs).remove(id);
          }
        } else if (inner.kind === "move") {
          const [span, ...rest] = inner.spans;
          if (span === undefined || rest.length > 0) return unkeyed();
          const id = inner.id.resolved(names);
          if (this.#locate(id, docs) === undefined)
            this.#keepMove(id, span, { kind: "list" }, names, docs);
          else this.#moved(id, span, names, docs);
        } else unkinded(this.content);
        break;
      }
      default:
        unkinded(this.content);
    }
    this.#tally(docs);
  }

  /** One key of `id`'s item assigned `value`, or unset when there is none, when the list holds
   * it and the set's rank stands past the key's floor ({@link Last}). */
  #assigned(id: ItemId, key: string, value: Value | undefined, docs: Set<Doc>): void {
    const at = this.#locate(id, docs);
    if (at === undefined) return;
    const rank = this.#rank?.at(this.#op);
    if (rank !== undefined) {
      const ids = this.#entry(id, docs);
      const floor = ids.assigned(id, key);
      if (!rank.admits(floor)) return;
      if (rank.moves(floor)) ids.assign(id, key, rank);
    }
    const item = (this.#held.get(incOf(at.run)) ?? unread()).item(this.router, at);
    if (item !== undefined) item.value = Fold.assign(item.value, key, value);
  }

  /** One keyed op on the entries of `id`'s item, when the container holds it ({@link Holds}): as
   * {@link Fold.#keyed} on a keyed container's, none where a floor it meets outranks it
   * ({@link Framed}). */
  #within(id: ItemId, path: readonly string[], edit: Edit, docs: Set<Doc>): void {
    const at = this.#locate(id, docs);
    if (at === undefined) return;
    const plan = (this.#declared ?? unkinded(this.content)).plan(path, edit);
    const rank = this.#rank?.at(this.#op);
    const item = (this.#held.get(incOf(at.run)) ?? unread()).item(this.router, at);
    if (item === undefined) return;
    item.keyed ??= new Slots(0);
    Fold.#apply(item.keyed, plan, rank);
  }

  /** `plan` at `rank` on the entries of one item's declared keys, as {@link Fold.#act} on a keyed
   * container's chunks. */
  static #apply(slots: Slots, plan: Plan, rank: Rank | undefined): void {
    const act = plan.act;
    if (rank !== undefined) {
      for (const name of plan.heads) {
        const slot = slots.slot(name);
        if (slot?.strip === true && !rank.admits(slot.floor)) return;
      }
      if (act.kind !== "none" && !rank.admits(slots.slot(act.name)?.floor)) return;
    }
    for (const name of plan.heads) if (slots.get(name) === undefined) slots.reach(name, null);
    switch (act.kind) {
      case "put":
        slots.put(act.name, act.value, rank);
        return;
      case "sum": {
        const entry = slots.get(act.name);
        const held = entry === undefined ? 0n : entry;
        const sum = typeof held === "bigint" ? held + BigInt(act.difference) : undefined;
        if (sum === undefined || BigInt.asIntN(64, sum) !== sum)
          throw new EmbeddedInvariantError(
            "sequence: a count's entry that is not an integer sum within 64 bits",
          );
        slots.sum(act.name, sum);
        return;
      }
      case "take":
        slots.take(act.name, rank);
        return;
      case "strip": {
        const head = slots.get(act.name);
        const [, left] = slots.strip(act.name, rank, []);
        if (rank !== undefined) slots.marked(act.name, rank, true, left > 0 ? head : undefined);
        return;
      }
      case "none":
    }
  }

  /** The documents one op read: the router and every document in `docs`. */
  #tally(docs: Set<Doc>): void {
    this.#documents += docs.size + 1;
    for (const doc of docs)
      this.#parts[doc[0] === "i" ? 0 : doc[0] === "c" || doc[0] === "s" ? 1 : 2] += 1;
  }

  /** One op of a tree's record by a call whose table `names` gives each place its index. */
  #node(op: Op, names: readonly number[]): void {
    const docs = new Set<Doc>();
    switch (op.kind) {
      case "nest": {
        const parent = op.parent?.resolved(names);
        if (this.#standing(parent, docs)) this.#nest(parent, op.spans, op.items, names, docs);
        break;
      }
      case "hang": {
        const id = op.id.resolved(names);
        const span = op.spans[0] ?? unkeyed();
        this.#hang(id, op.parent?.resolved(names), span, names, docs);
        break;
      }
      case "drop":
        this.#prune(op.id.resolved(names), docs);
        break;
      case "ahead": {
        const inner = op.op;
        if (inner.kind === "drop") {
          const id = inner.id.resolved(names);
          if (this.#shelf(id, docs).get(id) === undefined) this.#keep(id, { kind: "drop" }, docs);
          else this.#prune(id, docs);
        } else if (inner.kind === "hang") {
          const id = inner.id.resolved(names);
          const parent = inner.parent?.resolved(names);
          const span = inner.spans[0] ?? unkeyed();
          if (this.#shelf(id, docs).get(id) === undefined)
            this.#keepMove(
              id,
              span,
              parent === undefined ? { kind: "root" } : { kind: "under", id: parent },
              names,
              docs,
            );
          else this.#hang(id, parent, span, names, docs);
        } else unkinded(this.content);
        break;
      }
      case "set": {
        const id = op.id.resolved(names);
        if (this.#climb(id, undefined, docs) !== undefined)
          this.#assigned(id, op.key, op.value, docs);
        break;
      }
      case "keyed": {
        if (op.item === undefined) return unkinded(this.content);
        const id = op.item.resolved(names);
        if (this.#climb(id, undefined, docs) !== undefined)
          this.#within(id, op.path, op.edit, docs);
        break;
      }
      default:
        unkinded(this.content);
    }
    this.#tally(docs);
  }

  /** Whether `parent` stands, a root always. */
  #standing(parent: ItemId | undefined, docs: Set<Doc>): boolean {
    return parent === undefined || this.#climb(parent, undefined, docs) !== undefined;
  }

  /** The walk from `id` to its root: whether `under` stands on the way, `id` included; none when a
   * node on the way holds no entry. It stops at a node this record found standing unless `under`
   * is one too and not yet met: every node above an owned one is owned, so `under` stands above
   * it only then (flat-tree.md §2.4). */
  #climb(id: ItemId, under: ItemId | undefined, docs: Set<Doc>): boolean | undefined {
    let at: ItemId | undefined = id;
    let met = false;
    const path: string[] = [];
    while (at !== undefined) {
      const name = at.name;
      met ||= under?.name === name;
      if (this.#owned.has(name) && (met || under === undefined || !this.#owned.has(under.name)))
        break;
      const entry = this.#shelf(at, docs).get(at);
      if (entry === undefined) return undefined;
      at = (entry.node ?? unnoded()).parent;
      path.push(name);
      this.#climbed += 1;
    }
    for (const name of path) this.#owned.add(name);
    return met;
  }

  /** Nodes under `parent` at the keys `spans` name. */
  #nest(
    parent: ItemId | undefined,
    spans: readonly Span[],
    items: readonly Item[],
    names: readonly number[],
    docs: Set<Doc>,
  ): void {
    this.#put(spans, items, names, new Node(parent), docs);
  }

  /** A move of `id` under `parent` to the key `span` names: no work when the node or its new
   * parent does not stand, or the parent stands under the node. */
  #hang(
    id: ItemId,
    parent: ItemId | undefined,
    span: Span,
    names: readonly number[],
    docs: Set<Doc>,
  ): void {
    if (this.#climb(id, undefined, docs) === undefined) return;
    if (parent !== undefined) {
      const under = this.#climb(parent, id, docs);
      if (under === undefined) return;
      if (under) {
        this.#cycles += 1;
        return;
      }
    }
    if (!this.#moved(id, span, names, docs)) return;
    const moved = this.#entry(id, docs).get(id)?.node;
    if (moved !== undefined) moved.parent = parent;
  }

  /** A drop of `id` when it stands: its item taken and its entry removed, its subtree retracted
   * with it. */
  #prune(id: ItemId, docs: Set<Doc>): void {
    const stands = this.#climb(id, undefined, docs) !== undefined;
    this.#owned.clear();
    if (!stands) return;
    const key = this.#locate(id, docs);
    if (key === undefined) return;
    (this.#held.get(incOf(key.run)) ?? unread()).take(this.router, key);
    this.#entry(id, docs).remove(id);
  }

  /** `object` with `key` assigned `value`, or unset when there is none. */
  static assign(this: void, object: Value, key: string, value: Value | undefined): Value {
    const fields = Values.object(object);
    if (fields === undefined)
      throw new EmbeddedInvariantError("sequence: a set on an item that is not an object");
    const out: Record<string, Value> = {};
    for (const [name, held] of Object.entries(fields))
      if (name !== key && held !== undefined) out[name] = held;
    if (value !== undefined) out[key] = value;
    return out;
  }

  /** Writes every chunk the fold touched, re-keying one past `bound`; new incarnations count from
   * `next`, and the maps are made at `version`. */
  finish(bound: Bound, next: Next, version: number): Folded {
    this.#last = undefined;
    const queue = this.#touched;
    this.#touched = [];
    const chunks: Chunk[] = [];
    const maps: KeyMap[] = [];
    let byLevels = 0;
    const seats = new Map<Inc, Entry[]>();
    const encoded = new Map<Inc, Uint8Array>();
    for (let inc = queue.pop(); inc !== undefined; inc = queue.pop()) {
      const chunk = this.#held.get(inc);
      if (chunk === undefined) continue;
      this.#held.delete(inc);
      const bytes = chunk.encode();
      const chars = chunk.text.chars;
      const [runs, deep] = chunk.runs;
      const over = bytes.length > bound.bytes || chars > bound.chars;
      const only = chunk.text.segs[0];
      const flat =
        chunk.text.segs.length <= 1 &&
        (only === undefined || (only.run.length === 1 && only.off === 0));
      const parts =
        over && chars >= 2 ? 2 : (over || runs > bound.runs || deep > bound.runs) && !flat ? 1 : 0;
      if (parts === 0) {
        // A chunk this finish made is seated at its end, its entry as it was made.
        if (this.router.holds(inc)) {
          const entry = this.router.entry(inc);
          entry.version = version;
          entry.chars = chars;
        }
        encoded.set(inc, bytes);
        chunks.push(chunk);
        continue;
      }
      if (!over && runs <= bound.runs) byLevels += 1;
      const [made, map] = rekey(chunk, parts, next, version, this.router);
      const entries: Entry[] = made.map((each) => ({
        inc: each.inc,
        version,
        chars: each.text.chars,
      }));
      seats.set(inc, entries);
      maps.push(map);
      for (const each of made) {
        queue.push(each.inc);
        this.#held.set(each.inc, each);
      }
    }
    const seated = this.router.seat(seats);
    this.#rekeyed(maps);
    const shelved = this.#shelved.filter((number) => this.#changed.has(number));
    this.#shelved = [];
    const [ids, shelvedSplits] = Fold.shelve(
      this.index,
      this.#ids,
      shelved,
      bound,
      next,
      version,
      encoded,
    );
    const [slots, restocked] = this.#restock(bound, next, version, encoded);
    const splits = shelvedSplits + restocked;
    if (this.content === "marks") for (const chunk of chunks) this.#named.count(chunk, 1);
    const counts = this.#named;
    this.#named = new Counts();
    const values = [...this.#heldValues.values()].sort((a, b) => a.number - b.number);
    this.#heldValues.clear();
    this.#seenValues.clear();
    return {
      router: this.router,
      chunks,
      maps,
      reads: this.#reads,
      translated: this.#translated.size,
      byLevels,
      seated,
      walked: this.#walked,
      index: this.index,
      ids,
      splits,
      documents: this.#documents,
      parts: [...this.#parts],
      cycles: this.#cycles,
      climbed: this.#climbed,
      directory: this.directory,
      slots,
      valued: this.valued,
      values,
      counts,
      encoded,
      kept: this.#kept,
      met: this.#met,
    };
  }

  /** The entries of every index chunk the fold read whose key a re-key of this fold moved, written
   * at their new keys. */
  #rekeyed(made: readonly KeyMap[]): void {
    if (made.length === 0) return;
    const maps = new KeyMaps();
    for (const map of made) maps.insert(map);
    const replaced = new Set(made.map((map) => map.inc));
    for (const number of this.#shelved) {
      const ids = this.#ids.get(number);
      if (ids === undefined) continue;
      ids.entries.forEach((entry, at) => {
        if (!replaced.has(incOf(entry.run))) return;
        const pieces = maps.current(
          { run: entry.run, off: entry.off, len: 1 },
          Number.MAX_SAFE_INTEGER,
          new Set(),
        );
        const key = pieces[0];
        if (key === undefined || pieces.length !== 1) return unkeyed();
        ids.entries[at] = { id: entry.id, run: key.run, off: key.off, node: entry.node };
        this.#changed.add(number);
      });
    }
  }

  /** Every index chunk of `queue`, one past `bound`'s bytes split in two by id, new numbers
   * counted from `next`; the bytes of each it answers that the check encoded, in `encoded`. */
  static shelve(
    this: void,
    index: Index,
    held: Map<Inc, Ids>,
    queue: Inc[],
    bound: Bound,
    next: Next,
    version: number,
    encoded: Map<Inc, Uint8Array>,
  ): [Ids[], number] {
    const out: Ids[] = [];
    let splits = 0;
    const seats = new Seats<ItemId>();
    for (let number = queue.pop(); number !== undefined; number = queue.pop()) {
      const ids = held.get(number);
      if (ids === undefined) continue;
      held.delete(number);
      const bytes = ids.entries.length + ids.kept.length >= 2 ? ids.encode() : undefined;
      if (bytes !== undefined && bytes.length > bound.bytes) {
        // The middle of its entries and its kept ops together: a writer's kept ops lie past its
        // last put, so the entries' middle alone would leave every one in the upper half.
        const all = [...ids.entries.map((placed) => placed.id), ...ids.kept.map((kept) => kept.id)];
        all.sort((a, b) => a.order(b));
        const first = all[Math.floor(all.length / 2)] ?? unread();
        const half = ids.entries.splice(below(ids.entries, first));
        const late = ids.kept.splice(below(ids.kept, first));
        const assigned = ids.sets.splice(below(ids.sets, first));
        next.inc += 1;
        seats.split(number, { number: next.inc, first, version, entries: 0 });
        splits += 1;
        queue.push(number, next.inc);
        held.set(next.inc, new Ids(next.inc, half, late, assigned));
        held.set(number, ids);
        continue;
      }
      const shelf = seats.shelf(index, number);
      shelf.version = version;
      shelf.entries = ids.entries.length;
      if (bytes !== undefined) encoded.set(number, bytes);
      out.push(ids);
    }
    index.seat(seats);
    return [out, splits];
  }

  /** The views of a field of one container, at its root. */
  static alone(this: void, router: Router, chunks: readonly Chunk[]): Views {
    const view: View = { router, chunks, ids: [], slots: [], values: [] };
    return {
      view: (address) => {
        if (address.length > 0)
          throw new EmbeddedInvariantError("sequence: a nested container of a field of one");
        return view;
      },
    };
  }

  /** Every container of a field of `kind`: its root, then each text, rich text, list and tree its
   * declared maps hold, depth first in their declared order ({@link Nesting}). */
  static addresses(this: void, kind: Kind): Address[] {
    const out: Address[] = [[]];
    Fold.#nested(kind, [], out);
    return out;
  }

  static #nested(kind: Kind, path: string[], out: Address[]): void {
    if (kind.kind !== "map") return;
    for (const [key, inner] of kind.fields) {
      path.push(key);
      if (inner.kind === "map") Fold.#nested(inner, path, out);
      else if (CONTAINED.has(inner.kind)) out.push([...path]);
      path.pop();
    }
  }

  /** The content of a container of `kind`. */
  static content(this: void, kind: Kind): Content {
    switch (kind.kind) {
      case "text":
        return "text";
      case "rich":
        return "marks";
      case "list":
        return "list";
      case "tree":
        return "tree";
      case "map":
      case "set":
      case "count":
      case "cell":
        return "keyed";
      case "value":
        throw new EmbeddedInvariantError("sequence: a plain value is no container");
    }
  }

  /** A field of `kind`'s value, from its containers as `views` holds them: a nested container's
   * key renders its value while its entry stands or its value is not its kind's empty one, and
   * is absent otherwise ({@link Unwritten}, {@link Omitted}). */
  static render(this: void, kind: Kind, views: Views): Value {
    return Fold.placed(kind, (address, inner) => Fold.value(inner, views.view(address)));
  }

  /** A field of `kind`'s value from each container's own, `value` answering the one at an address
   * of a kind, as {@link render} places them. */
  static placed(this: void, kind: Kind, value: (address: Address, kind: Kind) => Value): Value {
    let root = value([], kind);
    for (const address of Fold.addresses(kind).slice(1)) {
      const inner = Fold.at(kind, address);
      const held = value(address, inner);
      const shown = !Values.equal(held, Schema.empty(inner));
      root = Fold.#lodged(root, address, 0, held, shown) ?? root;
    }
    return root;
  }

  /** A list's items as `chunks` hold them, each rendered as a field's value holds it. */
  static listed(this: void, kind: Kind, chunks: readonly Chunk[]): Value[] {
    if (kind.kind !== "list")
      throw new EmbeddedInvariantError("sequence: a list's items of no list");
    const identity = Fold.#identity(kind.item);
    return List.render(chunks).map((item) =>
      identity === "value" ? item.value : Fold.#shown(item, undefined, kind.item),
    );
  }

  /** A tree's node as it renders, its parent's given, `declared` its kind. */
  static node(this: void, item: Item, parent: ItemId | undefined, declared: Kind): Value {
    return Fold.#shown(item, parent, declared);
  }

  /** The kind at a container's address. */
  static at(this: void, kind: Kind, address: Address): Kind {
    let at: Kind | undefined = kind;
    for (const key of address) at = at === undefined ? undefined : Schema.field(at, key);
    if (at === undefined) throw new EmbeddedInvariantError("sequence: an address its kind lacks");
    return at;
  }

  /** `at` with `value` at `path` from `depth`, where its entry stands or `shown`; the maps on the
   * way rendered when `shown` and absent. */
  static #lodged(
    at: Value | undefined,
    path: Address,
    depth: number,
    value: Value,
    shown: boolean,
  ): Value | undefined {
    const key = path[depth] ?? "";
    const fields = Values.object(at);
    if (at !== undefined && fields === undefined)
      throw new EmbeddedInvariantError("sequence: a nested container under a value not a map");
    const held = fields?.[key];
    if (depth + 1 === path.length)
      return held !== undefined || shown ? { ...fields, [key]: value } : at;
    const child = Fold.#lodged(held, path, depth + 1, value, shown);
    return child === undefined || child === held ? at : { ...fields, [key]: child };
  }

  /** The value `written` holds at `path`, none where a key on the way is absent. */
  static reached(this: void, written: Value, path: Address): Value | undefined {
    let at: Value | undefined = written;
    for (const key of path) at = Values.get(at, key);
    return at;
  }

  /** One container of `kind`'s value: a text's string, a rich text's `{ marks, text }`, a list's
   * items and a tree's nodes in pre-order, each object item with its `_id` ({@link Opaque}) and
   * each node but a root with its `parent`'s, and a keyed container's value. */
  static value(this: void, kind: Kind, view: View): Value {
    switch (kind.kind) {
      case "text": {
        let out = "";
        for (const chunk of view.chunks) out += chunk.text.render();
        return out;
      }
      case "rich": {
        let text = "";
        for (const chunk of view.chunks) text += chunk.text.render();
        const marks = Marks.shown(view.chunks, view.values).map(({ from, key, to, value }) => ({
          from,
          key,
          to,
          value,
        }));
        return { marks, text };
      }
      case "list":
        return Fold.listed(kind, view.chunks);
      case "tree": {
        Fold.#identity(kind.item);
        return Tree.render(view.chunks, view.ids).map((node) =>
          Fold.#shown(node.item, node.parent, kind.item),
        );
      }
      case "map":
      case "set":
      case "count":
      case "cell":
        return new Keyeds(kind).render(view.slots);
      case "value":
        throw new EmbeddedInvariantError("sequence: a plain value is no container");
    }
  }

  /** How a list's or tree's items of `item` are told apart: an object item by its `_id`, a plain
   * value by value and occurrence ({@link Plain}). */
  static #identity(item: Kind): Identity {
    if (item.kind === "value") return "value";
    if (item.kind === "map" && item.fields.every(([, inner]) => Fold.#entered(inner))) return "id";
    throw new EmbeddedInvariantError(
      "sequence: a sequence kind nested in a list item or tree node: the chunk core keys none",
    );
  }

  /** Whether a declared key of `kind` is held as keyed entries alone ({@link Holds}). */
  static #entered(kind: Kind): boolean {
    switch (kind.kind) {
      case "count":
      case "set":
      case "cell":
        return true;
      case "map":
        return kind.fields.every(([, inner]) => Fold.#entered(inner));
      default:
        return false;
    }
  }

  /** An object item as it renders: its plain keys, its declared keys as its entries render them
   * under `declared`, its `_id`, and a node's `parent`. */
  static #shown(item: Item, parent: ItemId | undefined, declared: Kind): Value {
    const fields = Values.object(item.value);
    if (fields === undefined)
      throw new EmbeddedInvariantError("sequence: an object list's item that is not an object");
    const out: Record<string, Value> = {};
    for (const [key, value] of Object.entries(fields)) if (value !== undefined) out[key] = value;
    const nested =
      item.keyed === undefined
        ? undefined
        : Values.object(new Keyeds(declared).render([item.keyed]));
    for (const [key, value] of Object.entries(nested ?? {}))
      if (value !== undefined) out[key] = value;
    out._id = item.id.text;
    if (parent !== undefined) out.parent = parent.text;
    return out;
  }

  /** {@link Paged}: the most bytes a chunk spells past what it holds (its segments, marks and
   * text's length), a list's or tree's item past its value's Convex size (its id and key) and an
   * index entry, as `bench/oracle` `carry` measured each (2026-11-30): a text cut at 4,090 of
   * 4,096 characters and not at 16,300 in four, a list of 8,000 empty items in 16 chunks and its
   * index of 5,000 ids in 16. */
  static readonly #SPELLED = { chunk: 16, item: 6, entry: 16 } as const;

  /** {@link Replay}: the documents past its control a field of `kind` holding `value` takes once
   * a fold writes it whole, as a hold's start does, each once ({@link Started}): a container's
   * first chunk, and a list's or tree's index; and past `bound`, each chunk a re-key cuts from
   * them and its map, which halves a chunk until each part is within `bound` (so its pieces are
   * the least power of two that holds its Convex size), and each index chunk and keyed container's
   * entry chunk a split cuts, which halves alike and writes no map. A re-key halves a text by its
   * chars, not its bytes, so a text's part is counted as though each of its chars were as wide as
   * its widest, which no cut of it exceeds.
   * `crates/sequence/src/chunk/fold.rs` (`documents`) is the same. */
  static documents(this: void, kind: Kind, value: Value, bound: Bound): number {
    const pieces = (bytes: number): number => {
      let parts = 1;
      while (Math.ceil(bytes / parts) + Fold.#SPELLED.chunk > bound.bytes) parts *= 2;
      return parts;
    };
    const cuts = (text: string, bytes: number): number => {
      let [chars, widest, utf8] = [0, 0, 0];
      for (const char of text) {
        const point = char.codePointAt(0) ?? 0;
        const width = point < 0x80 ? 1 : point < 0x800 ? 2 : point < 0x10000 ? 3 : 4;
        chars += 1;
        utf8 += width;
        widest = Math.max(widest, width);
      }
      const spelled = bytes - utf8 + Fold.#SPELLED.chunk;
      let parts = 1;
      while (
        Math.ceil(chars / parts) * widest + spelled > bound.bytes ||
        Math.ceil(chars / parts) > bound.chars
      )
        parts *= 2;
      return parts;
    };
    let documents = 0;
    let nested = 0;
    let keyed = 0;
    for (const address of Fold.addresses(kind)) {
      const at = address.length === 0 ? value : Fold.reached(value, address);
      const bytes = at === undefined ? 0 : DocumentSize.value(at);
      switch (Fold.content(Fold.at(kind, address))) {
        case "text":
        case "marks":
          documents += 1 + 2 * ((typeof at === "string" ? cuts(at, bytes) : pieces(bytes)) - 1);
          break;
        case "list":
        case "tree": {
          const items = Array.isArray(at) ? at.length : 0;
          documents +=
            2 +
            2 * (pieces(bytes + items * Fold.#SPELLED.item) - 1) +
            (pieces(items * Fold.#SPELLED.entry) - 1);
          break;
        }
        case "keyed":
          keyed = bytes;
          documents += 1;
          continue;
      }
      if (address.length > 0) nested += bytes;
    }
    return documents + pieces(Math.max(0, keyed - nested)) - 1;
  }

  /** {@link Replay}: the bytes a fold writing a field of `kind` holding `value` whole writes into
   * the documents {@link Fold.documents} counts, past each one's framing: a container's content at
   * its Convex size and a chunk's spelling, a list's or tree's items each spelled with its id and
   * key and its index entry, and a keyed container's own content past the containers nested in it.
   * `crates/sequence/src/chunk/fold.rs` (`bytes`) is the same. */
  static bytes(this: void, kind: Kind, value: Value): number {
    let bytes = 0;
    let nested = 0;
    let keyed: number | undefined;
    for (const address of Fold.addresses(kind)) {
      const at = address.length === 0 ? value : Fold.reached(value, address);
      const size = at === undefined ? 0 : DocumentSize.value(at);
      switch (Fold.content(Fold.at(kind, address))) {
        case "text":
        case "marks":
          bytes += size + Fold.#SPELLED.chunk;
          break;
        case "list":
        case "tree": {
          const items = Array.isArray(at) ? at.length : 0;
          bytes +=
            size + items * (Fold.#SPELLED.item + Fold.#SPELLED.entry) + 2 * Fold.#SPELLED.chunk;
          break;
        }
        case "keyed":
          keyed = size;
          continue;
      }
      if (address.length > 0) nested += size;
    }
    return bytes + (keyed === undefined ? 0 : Math.max(0, keyed - nested) + Fold.#SPELLED.chunk);
  }

  /** {@link Born}: the index a first state of `kind` adopts `value` under, past every one an item
   * of its lists and trees names by `_id` below the last index under `DICTIONARY`, so no id the
   * adoption or a later writer mints meets one it keeps ({@link List.keeps}) and the adoption
   * itself stays under `DICTIONARY`; 0 where it names none.
   * `crates/sequence/src/chunk/fold.rs` (`reserve`) is the same. */
  static reserve(this: void, kind: Kind, value: Value): number {
    let index = 0;
    for (const address of Fold.addresses(kind)) {
      const inner = Fold.at(kind, address).kind;
      const items = address.length === 0 ? value : Fold.reached(value, address);
      if ((inner !== "list" && inner !== "tree") || !Array.isArray(items)) continue;
      for (const item of items) {
        const named = Values.get(item, "_id");
        const who = typeof named === "string" ? ItemId.decode(named)?.author.who : undefined;
        if (typeof who === "number" && who + 1 < DICTIONARY) index = Math.max(index, who + 1);
      }
    }
    return index;
  }

  /** The ops that take a field of `kind`, its containers as `views` holds them, to `written`,
   * minted under `author`'s `counter`, one entry a container they change. `born`, a first
   * state's adoption under the index {@link Fold.reserve} gives: each new list or tree item naming
   * an `_id` keeps it ({@link Born}). */
  static diff(
    this: void,
    kind: Kind,
    views: Views,
    written: Value,
    author: Author,
    tie: Tie,
    counter: Counter,
    born = false,
  ): Edited[] {
    const out: Edited[] = [];
    for (const address of Fold.addresses(kind)) {
      const inner = Fold.at(kind, address);
      const now =
        address.length === 0
          ? written
          : (Fold.reached(written, address) ?? Schema.empty(inner) ?? null);
      const view = views.view(address);
      const ops = Fold.ops(inner, view, now, author, tie, counter, born);
      if (ops.length > 0) out.push({ address, ops });
    }
    return out;
  }

  /** One container's ops ({@link Diff}): a text's window deleted and inserted, a rich text's then
   * its marks, a list's and a tree's by `_id` or value, a keyed container's by key. */
  static ops(
    kind: Kind,
    view: View,
    written: Value,
    author: Author,
    tie: Tie,
    counter: Counter,
    born = false,
  ): Op[] {
    switch (kind.kind) {
      case "text": {
        if (typeof written !== "string")
          throw new EmbeddedInvalidArgumentError("a text's value is a string");
        return Fold.#text(Fold.#joined(view), written, author, tie, counter, view.router)[0];
      }
      case "rich": {
        const [text, marks] = Marks.written(written);
        const joined = Fold.#joined(view);
        const [ops, frame] = Fold.#text(joined, text, author, tie, counter, view.router);
        return [...ops, ...Marks.diff(joined, Marks.shown(view.chunks, view.values), frame, marks)];
      }
      case "list": {
        const identity = Fold.#identity(kind.item);
        const items = Fold.#items(written, "a list's value is an array");
        return List.diff(
          view.chunks,
          items,
          identity,
          author,
          tie,
          counter,
          view.router,
          born,
          kind.item,
        );
      }
      case "tree": {
        Fold.#identity(kind.item);
        const items = Fold.#items(written, "a tree's value is an array");
        return Tree.diff(
          view.chunks,
          view.ids,
          items,
          author,
          tie,
          counter,
          view.router,
          born,
          kind.item,
        );
      }
      case "map":
      case "set":
      case "count":
      case "cell": {
        return new Keyeds(kind).diff(view.slots, written);
      }
      case "value":
        throw new EmbeddedInvariantError("sequence: a plain value is no container");
    }
  }

  static #joined(view: View): Text {
    return new Text(view.chunks.flatMap((chunk) => chunk.text.segs));
  }

  static #items(written: Value, refusal: string): readonly Value[] {
    if (!Array.isArray(written)) throw new EmbeddedInvalidArgumentError(refusal);
    return written;
  }

  /** A text's diff and its frame: the chars between the common prefix and suffix deleted, and
   * `written`'s middle inserted between the two. */
  static #text(
    view: Text,
    written: string,
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
  ): [Op[], Frame] {
    const [prefix, before] = Fold.#prefix(view, written);
    const old = view.chars;
    let now = 0;
    for (const _ of written) now += 1;
    const [suffix, after] = Fold.#suffix(view, written, Math.min(old, now) - prefix);
    const ops: Op[] = [];
    const spans = view.spans(prefix, old - suffix);
    if (spans.length > 0) ops.push({ kind: "delete", spans });
    const middle = written.slice(before, written.length - after);
    let inserted: Span | undefined;
    if (middle.length > 0) {
      const left = prefix > 0 ? view.at(prefix - 1) : undefined;
      const right = view.at(old - suffix);
      const len = now - suffix - prefix;
      const { run, off } = Mint.run(
        left === undefined ? undefined : Key.char(left.run, left.off),
        right === undefined ? undefined : Key.char(right.run, right.off),
        len,
        author,
        tie,
        counter,
        router,
      );
      inserted = { run, off, len };
      ops.push({ kind: "insert", spans: [inserted], text: middle });
    }
    return [ops, { prefix, kept: old - suffix, chars: now, inserted }];
  }

  /** The chars and code units `view` and `written` share from their start, compared unit-wise a
   * segment at a time, backed off to a char boundary: nothing renders the view or collects either
   * text. `crates/sequence/src/chunk/fold.rs` compares UTF-8 bytes; both count the same chars. */
  static #prefix(view: Text, written: string): readonly [number, number] {
    let [chars, units] = [0, 0];
    for (const seg of view.segs) {
      const text = seg.text;
      let same = 0;
      while (same < text.length && text.charCodeAt(same) === written.charCodeAt(units + same))
        same += 1;
      if (same === text.length && units + same <= written.length) {
        chars += seg.len;
        units += same;
        continue;
      }
      if (same > 0 && Fold.#high(text.charCodeAt(same - 1))) same -= 1;
      chars += Fold.#points(text, 0, same);
      units += same;
      break;
    }
    return [chars, units];
  }

  /** The chars and code units `view` and `written` share at their end, at most `most` chars. */
  static #suffix(view: Text, written: string, most: number): readonly [number, number] {
    let [chars, units] = [0, 0];
    for (let index = view.segs.length - 1; index >= 0; index--) {
      const text = view.segs[index]?.text ?? "";
      const end = written.length - units;
      let same = 0;
      while (
        same < text.length &&
        same < end &&
        text.charCodeAt(text.length - 1 - same) === written.charCodeAt(end - 1 - same)
      )
        same += 1;
      const whole = same === text.length;
      if (same > 0 && same < text.length && Fold.#high(text.charCodeAt(text.length - 1 - same)))
        same -= 1;
      const n = Fold.#points(text, text.length - same, text.length);
      if (chars + n >= most) {
        let [take, cut] = [most - chars, text.length];
        while (take > 0) {
          cut -= cut >= 2 && Fold.#high(text.charCodeAt(cut - 2)) ? 2 : 1;
          take -= 1;
        }
        return [most, units + text.length - cut];
      }
      chars += n;
      units += same;
      if (!whole) break;
    }
    return [chars, units];
  }

  static #high(this: void, unit: number): boolean {
    return unit >= 0xd800 && unit <= 0xdbff;
  }

  /** The chars of `text` between code units `from` and `to`, each a boundary. */
  static #points(this: void, text: string, from: number, to: number): number {
    let n = 0;
    for (let at = from; at < to; at++) {
      const unit = text.charCodeAt(at);
      if (unit < 0xdc00 || unit > 0xdfff) n += 1;
    }
    return n;
  }
}
