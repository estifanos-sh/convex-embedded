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
 * A tree is a list whose id index entries hold each node's parent and its live children's heights,
 * so an ancestor walk reads index chunks alone. The last committed move stands; a move under the
 * node itself or its subtree is no work, the node left where it stood, which at a commit-order fold
 * is never under it ({@link Cycle}). A drop retracts the subtree without walking it, so an op on a
 * node one of whose ancestors holds no entry, or a put under one, is no work ({@link Retracted}).
 * A tree's record folds all or nothing: one that leaves a node it placed past the tree's levels is
 * put back whole and answered as its refusal ({@link Depth}).
 */
import type { Value } from "convex/values";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../../lib/error";
import { Values } from "../values";
import { Chunk } from "./codec";
import { Ids, Index, type Item, type ItemId, Node } from "./items";
import { type Author, Element, type Inc, Key, type Run, Runs } from "./key";
import { Directory, Keyeds, Slots } from "./keyed";
import { KeyMap, KeyMaps, type Moved } from "./map";
import { Marks, type Stretch } from "./marks";
import { type Counter, Mint } from "./mint";
import type { Op } from "./op";
import type { Entry, Router } from "./router";
import type { Kind } from "../schema";
import { Scalars, Seg, type Span, Text } from "./text";
import type { Cycle, Retracted } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Nesting } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Paged } from "../../../../../docs/spec/fields/log.yaml";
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
 * them, the window a diff reads), a tree's index chunks, and a keyed container's entry chunks in
 * directory order. */
export interface View {
  readonly router: Router;
  readonly chunks: readonly Chunk[];
  readonly ids: readonly Ids[];
  readonly slots: readonly Slots[];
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

const tooDeep = (deepest: number, levels: number): EmbeddedInadmissibleError =>
  new EmbeddedInadmissibleError("limitExceeded", {
    message: `a tree's node ${deepest} levels deep, past its ${levels}`,
  });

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
}

/** What a record of a tree touched, as it stood before, so a record past Depth is put back whole. */
interface Journal {
  readonly chunks: Map<Inc, Chunk>;
  readonly ids: Map<Inc, Ids>;
  readonly changed: Inc[];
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
      out.push({ start: start - lo, len: end - start, key: stretch.key, value: stretch.value });
  }
  return new Marks(out);
};

/** A chunk written again as `parts` runs of new incarnations, offsets 0 to n - 1 each, and the map
 * of its old keys. Its marks are positional, so a two-part re-key cuts them where the text is
 * cut. */
const rekey = (chunk: Chunk, parts: number, next: Next, version: number): [Chunk[], KeyMap] => {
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
  return [made, new KeyMap(chunk.inc, version, entries)];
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
  #cycles = 0;
  #climbed = 0;
  /** A keyed container's chunks the fold read, in the order it read them, and those an op
   * changed. */
  readonly #slots = new Map<Inc, Slots>();
  #filed: Inc[] = [];
  readonly #restocked = new Set<Inc>();

  /** `index`: a list's id index, through which its ops find their items. `levels`: a tree's
   * levels ({@link Depth}). `directory` and `kind`: a keyed container's, through which its ops
   * find their entries. */
  constructor(
    readonly content: Content,
    readonly router: Router,
    readonly maps: KeyMaps,
    readonly reader: Chunks,
    readonly index: Index = new Index(),
    readonly levels = 0,
    readonly directory: Directory = new Directory(),
    readonly kind: Kind = { kind: "cell" },
  ) {}

  /** A chunk of the container, read once a fold. */
  chunk(inc: Inc): Chunk {
    let held = this.#held.get(inc);
    if (held === undefined) {
      this.router.rank(inc);
      held = this.reader.read(inc);
      this.#reads += 1;
      this.#held.set(inc, held);
      this.#touched.push(inc);
    }
    const journal = this.#journal;
    if (journal !== undefined && !journal.chunks.has(inc)) journal.chunks.set(inc, held.clone());
    return held;
  }

  /** A span of a record by the writer of index `own`, in the keys of the standing incarnations. */
  current(span: Span, own: number): Span[] {
    return this.maps.current(
      { run: Runs.resolve(span.run, own), off: span.off, len: span.len },
      Number.MAX_SAFE_INTEGER,
      this.#translated,
    );
  }

  /** One record by the writer of index `own`, in commit order. A tree's record folds all or
   * nothing: one that leaves a node it placed past the tree's levels is put back whole and
   * answered as its refusal ({@link Depth}). */
  record(ops: readonly Op[], own: number): EmbeddedInadmissibleError | undefined {
    if (this.content !== "tree") {
      for (const op of ops) this.step(op, own);
      return undefined;
    }
    const journal: Journal = { chunks: new Map(), ids: new Map(), changed: [] };
    this.#journal = journal;
    const placed: ItemId[] = [];
    for (const op of ops) this.#node(op, own, placed);
    const deepest = this.#deepest(placed);
    this.#journal = undefined;
    if (deepest <= this.levels) return undefined;
    for (const [inc, chunk] of journal.chunks) this.#held.set(inc, chunk);
    for (const [number, ids] of journal.ids) this.#ids.set(number, ids);
    for (const number of journal.changed) this.#changed.delete(number);
    return tooDeep(deepest, this.levels);
  }

  /** One op of a record by the writer of index `own`, in commit order; a tree's folds by its
   * record. */
  step(op: Op, own: number): void {
    if (this.content === "list") {
      this.#list(op, own);
      return;
    }
    if (this.content === "keyed") {
      this.#keyed(op);
      return;
    }
    if (this.content === "tree")
      throw new EmbeddedInvariantError("sequence: a tree's op folded outside its record");
    if (this.content !== "text" && this.content !== "marks") unbuilt(this.content);
    switch (op.kind) {
      case "insert": {
        let rest = op.text;
        for (const span of op.spans) {
          const cut = Scalars.unit(rest, span.len);
          let from = rest.slice(0, cut);
          rest = rest.slice(cut);
          for (const piece of this.current(span, own)) {
            const at = Scalars.unit(from, piece.len);
            const part = from.slice(0, at);
            from = from.slice(at);
            this.chunk(incOf(piece.run)).place(this.router, Seg.of(piece.run, piece.off, part));
          }
        }
        return;
      }
      case "delete":
        for (const span of op.spans)
          for (const piece of this.current(span, own))
            this.#walked += this.chunk(incOf(piece.run)).strike(this.router, piece);
        return;
      case "mark":
        if (this.content !== "marks")
          throw new EmbeddedInvariantError("sequence: a mark on a container that holds no marks");
        for (const span of op.spans)
          for (const piece of this.current(span, own))
            this.#walked += this.chunk(incOf(piece.run)).paint(
              this.router,
              piece,
              op.key,
              op.value,
            );
        return;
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

  /** One keyed op in commit order. */
  #keyed(op: Op): void {
    if (op.kind !== "keyed") return unkinded(this.content);
    const plan = Keyeds.plan(this.kind, op.path, op.edit);
    const docs = new Set<Doc>();
    for (const name of plan.heads) {
      const [number, slots] = this.#file(name, docs);
      if (slots.get(name) === undefined && slots.put(name, null)) this.#restocked.add(number);
    }
    const act = plan.act;
    switch (act.kind) {
      case "put": {
        const [number, slots] = this.#file(act.name, docs);
        if (slots.put(act.name, act.value)) this.#restocked.add(number);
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
        if (slots.put(act.name, sum)) this.#restocked.add(number);
        break;
      }
      case "take": {
        const [number, slots] = this.#file(act.name, docs);
        if (slots.take(act.name)) this.#restocked.add(number);
        break;
      }
      case "strip": {
        let number: Inc | undefined = this.directory.find(act.name);
        while (number !== undefined) {
          if (this.#slotted(number, docs).strip(act.name) > 0) this.#restocked.add(number);
          number = this.directory.after(number, act.name);
        }
        break;
      }
      case "none":
    }
    this.#tally(docs);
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
      slots = this.reader.slots?.(number) ?? unindexed();
      this.#reads += 1;
      this.#slots.set(number, slots);
      this.#filed.push(number);
    }
    return slots;
  }

  /** Every keyed chunk an op changed, one past `bound`'s bytes split in two by name, new numbers
   * counted from `next`; answers them and the splits. */
  #restock(bound: Bound, next: Next, version: number): [Slots[], number] {
    const queue = this.#filed.filter((number) => this.#restocked.has(number));
    this.#filed = [];
    const out: Slots[] = [];
    let splits = 0;
    for (let number = queue.pop(); number !== undefined; number = queue.pop()) {
      const slots = this.#slots.get(number);
      if (slots === undefined) continue;
      this.#slots.delete(number);
      if (slots.entries.length >= 2 && slots.encode().length > bound.bytes) {
        const half = slots.entries.splice(Math.floor(slots.entries.length / 2));
        const first = half[0]?.name ?? unread();
        next.inc += 1;
        this.directory.seat(number, { number: next.inc, first, version, entries: 0 });
        splits += 1;
        queue.push(number, next.inc);
        this.#slots.set(next.inc, new Slots(next.inc, half));
        this.#slots.set(number, slots);
        continue;
      }
      const shelf = this.directory.shelf(number);
      shelf.version = version;
      shelf.entries = slots.entries.length;
      out.push(slots);
    }
    return [out, splits];
  }

  /** A span of a record by the writer of index `own` in the standing keys, each map it went
   * through named in `docs`. */
  #translate(span: Span, own: number, docs: Set<Doc>): Span[] {
    const read = new Set<Inc>();
    const pieces = this.maps.current(
      { run: Runs.resolve(span.run, own), off: span.off, len: span.len },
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
      ids = this.reader.ids?.(number) ?? unindexed();
      this.#reads += 1;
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
    const pieces = this.#translate({ run: placed.run, off: placed.off, len: 1 }, 0, docs);
    const key = pieces[0];
    if (key === undefined || pieces.length !== 1) return unkeyed();
    if (!Runs.equal(key.run, placed.run) || key.off !== placed.off)
      this.#entry(id, docs).set({ id, run: key.run, off: key.off, node: placed.node });
    const inc = incOf(key.run);
    docs.add(`c${inc}`);
    this.chunk(inc);
    return key;
  }

  /** A list's move: the item to the one key `span` names, when the list holds it and no item
   * stands there; its entry keeps its node. Answers whether it moved. */
  #moved(id: ItemId, span: Span, own: number, docs: Set<Doc>): boolean {
    const pieces = this.#translate(span, own, docs);
    const to = pieces[0];
    if (to === undefined || pieces.length !== 1) return unkeyed();
    const key = this.#locate(id, docs);
    if (key === undefined) return false;
    const into = incOf(to.run);
    docs.add(`c${into}`);
    const target = this.chunk(into);
    if (target.text.held(this.router, to).pieces.length > 0) return false;
    const item = (this.#held.get(incOf(key.run)) ?? unread()).take(this.router, key);
    if (item === undefined) return false;
    target.put(this.router, new Seg(to.run, to.off, 1, ""), [item]);
    const ids = this.#entry(id, docs);
    ids.set({ id, run: to.run, off: to.off, node: ids.get(id)?.node });
    return true;
  }

  /** Items at the keys `spans` name, one an item, each entry holding a copy of `node`: the ids
   * placed, none where an item stands already. */
  #put(
    spans: readonly Span[],
    items: readonly Item[],
    own: number,
    node: Node | undefined,
    docs: Set<Doc>,
  ): ItemId[] {
    const out: ItemId[] = [];
    let next = 0;
    for (const span of spans)
      for (const piece of this.#translate(span, own, docs)) {
        const placed: Item[] = [];
        for (let at = 0; at < piece.len; at++) {
          const item = items[next++];
          if (item === undefined)
            throw new EmbeddedInvariantError("sequence: a put's items as many as its keys");
          placed.push({ id: item.id.resolved(own), value: item.value });
        }
        const inc = incOf(piece.run);
        docs.add(`c${inc}`);
        const chunk = this.chunk(inc);
        if (!chunk.put(this.router, new Seg(piece.run, piece.off, piece.len, ""), placed)) continue;
        placed.forEach((item, at) => {
          out.push(item.id);
          this.#entry(item.id, docs).set({
            id: item.id,
            run: piece.run,
            off: piece.off + at,
            node: node?.clone(),
          });
        });
      }
    return out;
  }

  #list(op: Op, own: number): void {
    const docs = new Set<Doc>();
    switch (op.kind) {
      case "put":
        this.#put(op.spans, op.items, own, undefined, docs);
        break;
      case "drop": {
        const id = op.id.resolved(own);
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
        this.#moved(op.id.resolved(own), span, own, docs);
        break;
      }
      case "set":
        this.#assigned(op.id.resolved(own), op.key, op.value, docs);
        break;
      default:
        unkinded(this.content);
    }
    this.#tally(docs);
  }

  /** One key of `id`'s item assigned `value`, or unset when there is none, when the list holds
   * it. */
  #assigned(id: ItemId, key: string, value: Value | undefined, docs: Set<Doc>): void {
    const at = this.#locate(id, docs);
    if (at === undefined) return;
    const item = (this.#held.get(incOf(at.run)) ?? unread()).item(this.router, at);
    if (item !== undefined) item.value = Fold.assign(item.value, key, value);
  }

  /** The documents one op read: the router and every document in `docs`. */
  #tally(docs: Set<Doc>): void {
    this.#documents += docs.size + 1;
    for (const doc of docs)
      this.#parts[doc[0] === "i" ? 0 : doc[0] === "c" || doc[0] === "s" ? 1 : 2] += 1;
  }

  /** One op of a tree's record by the writer of index `own`; `placed` gathers the nodes it put or
   * moved. */
  #node(op: Op, own: number, placed: ItemId[]): void {
    const docs = new Set<Doc>();
    switch (op.kind) {
      case "nest": {
        const parent = op.parent?.resolved(own);
        if (this.#standing(parent, docs)) this.#nest(parent, op.spans, op.items, own, placed, docs);
        break;
      }
      case "hang": {
        const id = op.id.resolved(own);
        const span = op.spans[0] ?? unkeyed();
        if (this.#hang(id, op.parent?.resolved(own), span, own, docs)) placed.push(id);
        break;
      }
      case "drop":
        this.#prune(op.id.resolved(own), docs);
        break;
      case "set": {
        const id = op.id.resolved(own);
        if (this.#climb(id, undefined, docs) !== undefined)
          this.#assigned(id, op.key, op.value, docs);
        break;
      }
      default:
        unkinded(this.content);
    }
    this.#tally(docs);
  }

  /** The deepest level a node of `placed` reaches with its subtree, of those that stand. */
  #deepest(placed: readonly ItemId[]): number {
    const docs = new Set<Doc>();
    let deepest = 0;
    for (const id of placed) {
      const walk = this.#climb(id, undefined, docs);
      if (walk !== undefined)
        deepest = Math.max(deepest, walk[0] + this.#placed(id, docs).height - 1);
    }
    return deepest;
  }

  /** Whether `parent` stands, a root always. */
  #standing(parent: ItemId | undefined, docs: Set<Doc>): boolean {
    return parent === undefined || this.#climb(parent, undefined, docs) !== undefined;
  }

  /** The walk from `id` to its root: its level, a root's 1, and whether `under` stands on the way,
   * `id` included; none when a node on the way holds no entry. */
  #climb(
    id: ItemId,
    under: ItemId | undefined,
    docs: Set<Doc>,
  ): readonly [number, boolean] | undefined {
    let at: ItemId | undefined = id;
    let level = 0;
    let met = false;
    while (at !== undefined) {
      met ||= under?.name === at.name;
      const entry = this.#shelf(at, docs).get(at);
      if (entry === undefined) return undefined;
      at = (entry.node ?? unnoded()).parent;
      level += 1;
      this.#climbed += 1;
    }
    return [level, met];
  }

  #placed(id: ItemId, docs: Set<Doc>): Node {
    return (this.#shelf(id, docs).get(id)?.node ?? unnoded()).clone();
  }

  /** Nodes under `parent` at the keys `spans` name, each counted a leaf at its parent. */
  #nest(
    parent: ItemId | undefined,
    spans: readonly Span[],
    items: readonly Item[],
    own: number,
    placed: ItemId[],
    docs: Set<Doc>,
  ): void {
    for (const id of this.#put(spans, items, own, new Node(parent), docs)) {
      this.#regrow(parent, 0, 1, docs);
      placed.push(id);
    }
  }

  /** A move of `id` under `parent` to the key `span` names: no work when the node or its new
   * parent does not stand, or the parent stands under the node. Answers whether it moved. */
  #hang(id: ItemId, parent: ItemId | undefined, span: Span, own: number, docs: Set<Doc>): boolean {
    if (this.#climb(id, undefined, docs) === undefined) return false;
    if (parent !== undefined) {
      const walk = this.#climb(parent, id, docs);
      if (walk === undefined) return false;
      if (walk[1]) {
        this.#cycles += 1;
        return false;
      }
    }
    const node = this.#placed(id, docs);
    if (!this.#moved(id, span, own, docs)) return false;
    const moved = this.#entry(id, docs).get(id)?.node;
    if (moved !== undefined) moved.parent = parent;
    const height = node.height;
    this.#regrow(node.parent, height, 0, docs);
    this.#regrow(parent, 0, height, docs);
    return true;
  }

  /** A drop of `id` when it stands: its item taken and its entry removed, its subtree retracted
   * with it. */
  #prune(id: ItemId, docs: Set<Doc>): void {
    if (this.#climb(id, undefined, docs) === undefined) return;
    const node = this.#placed(id, docs);
    const key = this.#locate(id, docs);
    if (key === undefined) return;
    (this.#held.get(incOf(key.run)) ?? unread()).take(this.router, key);
    this.#entry(id, docs).remove(id);
    this.#regrow(node.parent, node.height, 0, docs);
  }

  /** A child's height counted again at `parent`, from `was` to `now` (zero: none), and up its
   * ancestors while a height changes. */
  #regrow(parent: ItemId | undefined, was: number, now: number, docs: Set<Doc>): void {
    let at = parent;
    while (at !== undefined && was !== now) {
      const node = this.#entry(at, docs).get(at)?.node;
      if (node === undefined) return;
      const before = node.height;
      node.regrown(was, now);
      [was, now] = [before, node.height];
      at = node.parent;
    }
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
    const queue = this.#touched;
    this.#touched = [];
    const chunks: Chunk[] = [];
    const maps: KeyMap[] = [];
    let byLevels = 0;
    for (let inc = queue.pop(); inc !== undefined; inc = queue.pop()) {
      const chunk = this.#held.get(inc);
      if (chunk === undefined) continue;
      this.#held.delete(inc);
      const bytes = chunk.encode().length;
      const chars = chunk.text.chars;
      const [runs, deep] = chunk.runs;
      const over = bytes > bound.bytes || chars > bound.chars;
      const only = chunk.text.segs[0];
      const flat =
        chunk.text.segs.length <= 1 &&
        (only === undefined || (only.run.length === 1 && only.off === 0));
      const parts =
        over && chars >= 2 ? 2 : (over || runs > bound.runs || deep > bound.runs) && !flat ? 1 : 0;
      if (parts === 0) {
        const entry = this.router.entry(inc);
        entry.version = version;
        entry.chars = chars;
        chunks.push(chunk);
        continue;
      }
      if (!over && runs <= bound.runs) byLevels += 1;
      const [made, map] = rekey(chunk, parts, next, version);
      const entries: Entry[] = made.map((each) => ({
        inc: each.inc,
        version,
        chars: each.text.chars,
      }));
      this.router.seat(inc, entries);
      maps.push(map);
      for (const each of made) {
        queue.push(each.inc);
        this.#held.set(each.inc, each);
      }
    }
    this.#rekeyed(maps);
    const shelved = this.#shelved.filter((number) => this.#changed.has(number));
    this.#shelved = [];
    const [ids, shelvedSplits] = Fold.shelve(this.index, this.#ids, shelved, bound, next, version);
    const [slots, restocked] = this.#restock(bound, next, version);
    const splits = shelvedSplits + restocked;
    return {
      router: this.router,
      chunks,
      maps,
      reads: this.#reads,
      translated: this.#translated.size,
      byLevels,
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
   * counted from `next`. */
  static shelve(
    this: void,
    index: Index,
    held: Map<Inc, Ids>,
    queue: Inc[],
    bound: Bound,
    next: Next,
    version: number,
  ): [Ids[], number] {
    const out: Ids[] = [];
    let splits = 0;
    for (let number = queue.pop(); number !== undefined; number = queue.pop()) {
      const ids = held.get(number);
      if (ids === undefined) continue;
      held.delete(number);
      if (ids.entries.length >= 2 && ids.encode().length > bound.bytes) {
        const half = ids.entries.splice(Math.floor(ids.entries.length / 2));
        const first = half[0] ?? unread();
        next.inc += 1;
        index.seat(number, { number: next.inc, first: first.id, version, entries: 0 });
        splits += 1;
        queue.push(number, next.inc);
        held.set(next.inc, new Ids(next.inc, half));
        held.set(number, ids);
        continue;
      }
      const shelf = index.shelf(number);
      shelf.version = version;
      shelf.entries = ids.entries.length;
      out.push(ids);
    }
    return [out, splits];
  }

  /** The views of a field of one container, at its root. */
  static alone(this: void, router: Router, chunks: readonly Chunk[]): Views {
    const view: View = { router, chunks, ids: [], slots: [] };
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

  /** A field of `kind`'s value, from its containers as `views` holds them. */
  static render(this: void, kind: Kind, views: Views): Value {
    const content = Fold.content(kind);
    if (content !== "text") unbuilt(content);
    let out = "";
    for (const chunk of views.view([]).chunks) out += chunk.text.render();
    return out;
  }

  /** The ops that take a field of `kind`, its containers as `views` holds them, to `written`,
   * minted under `author`'s `counter`, one entry a container they change; `levels` is a root
   * tree's ({@link Depth}). A text's: the chars between the common prefix and suffix deleted, and
   * `written`'s middle inserted between the two. */
  static diff(
    this: void,
    kind: Kind,
    views: Views,
    written: Value,
    author: Author,
    counter: Counter,
    _levels: number,
  ): Edited[] {
    const content = Fold.content(kind);
    if (content !== "text") unbuilt(content);
    if (typeof written !== "string")
      throw new EmbeddedInvalidArgumentError("a text's value is a string");
    const view = views.view([]);
    const ops = Fold.#text(
      new Text(view.chunks.flatMap((chunk) => chunk.text.segs)),
      written,
      author,
      counter,
      view.router,
    );
    return ops.length === 0 ? [] : [{ address: [], ops }];
  }

  static #text(
    view: Text,
    written: string,
    author: Author,
    counter: Counter,
    router: Router,
  ): Op[] {
    const old = Array.from(view.render());
    const now = Array.from(written);
    let prefix = 0;
    while (prefix < old.length && prefix < now.length && old[prefix] === now[prefix]) prefix += 1;
    let suffix = 0;
    while (
      suffix < Math.min(old.length, now.length) - prefix &&
      old[old.length - 1 - suffix] === now[now.length - 1 - suffix]
    )
      suffix += 1;
    const ops: Op[] = [];
    const spans = view.spans(prefix, old.length - suffix);
    if (spans.length > 0) ops.push({ kind: "delete", spans });
    const middle = now.slice(prefix, now.length - suffix).join("");
    if (middle.length > 0) {
      const left = prefix > 0 ? view.at(prefix - 1) : undefined;
      const right = view.at(old.length - suffix);
      const len = now.length - suffix - prefix;
      const { run, off } = Mint.run(
        left === undefined ? undefined : Key.char(left.run, left.off),
        right === undefined ? undefined : Key.char(right.run, right.off),
        len,
        author,
        counter,
        router,
      );
      ops.push({ kind: "insert", spans: [{ run, off, len }], text: middle });
    }
    return ops;
  }
}
