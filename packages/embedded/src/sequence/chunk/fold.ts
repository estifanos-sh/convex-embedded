/** {@link Cycle} {@link Retracted} */
import type { Value } from "convex/values";

import {
  type EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../../lib/error";
import { type Kind, emptyValue, fieldKind, keyedItem } from "../schema";
import { Values, compareBytes, equalValues, valueField, valueObject } from "../values";
import { Chunk } from "./codec";
import { type Hung, type Item, ItemId, type Kept, type Placed, type Then } from "./items";
import { Index } from "./index";
import { Ids } from "./ids";
import { Node } from "./node";
import { type Identity, diffList, renderList } from "./list";
import {
  DICTIONARY,
  type Inc,
  Key,
  type Run,
  incElement,
  resolveRun,
  runAuthor,
  sameRun,
} from "./key";
import { type Author } from "./author";
import type { Tie } from "./tie";
import type { Edit } from "./edits";
import { Keyeds, type Plan } from "./keyed";
import type { Rank } from "./rank";
import { Directory } from "./shelves";
import { Slots } from "./slots";
import { KeyMap, type Moved } from "./map";
import { KeyMaps } from "./keymaps";
import { type Frame, Marks, type Stretch } from "./marks";
import { type Counter, mintRun } from "./mint";
import { type Window, Windows, windows } from "../windows";
import type { Op } from "./op";
import { type Entry, Router } from "./router";
import { Seats } from "./seats";
import { type Span, Text } from "./text";
import { scalarUnit } from "./scalars";
import { Seg, textSeg } from "./seg";
import { diffTree, renderTree } from "./tree";
import { Counts } from "./counts";
import { Valued } from "./valued";
import { Hold } from "./hold";
import { Unordered } from "./order";
import type { Values as MarkValues } from "./values";
import type { Cycle, Framed, Retracted } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Born, Holds, Last } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Diff,
  Composed,
  Omitted,
  Opaque,
  Unwritten,
  Values as Plain,
} from "../../../../../docs/spec/fields/kinds.yaml";
import type { Follow, Paged, Valued as Held } from "../../../../../docs/spec/fields/log.yaml";
import type { Ahead, Once } from "../../../../../docs/spec/sync/peers.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";
import { point } from "../point";

export type Content = "text" | "marks" | "list" | "tree" | "keyed";

/** {@link Composed} */
const CONTAINED = new Set<Kind["kind"]>(["text", "rich", "list", "tree"]);

/** {@link Composed} */
const FIRST = 1;

const unbuilt = (content: Content): never => {
  throw new EmbeddedInvariantError(`sequence: the chunk fold does not fold ${content} yet`);
};

/** {@link Composed} */
export type Address = readonly string[];

export interface View {
  readonly router: Router;
  readonly maps: KeyMaps;
  readonly chunks: readonly Chunk[];
  readonly ids: readonly Ids[];
  readonly slots: readonly Slots[];
  readonly values: readonly MarkValues[];
}

export interface Views {
  view(address: Address): View;
}

export interface Edited {
  readonly address: Address;
  readonly ops: readonly Op[];
}

export interface Chunks {
  read(inc: Inc): Chunk;
  ids?(number: Inc): Ids;
  slots?(number: Inc): Slots;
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

type Doc = `c${number}` | `i${number}` | `m${number}` | `s${number}`;

/** {@link Paged} */
export interface Bound {
  readonly bytes: number;
  readonly chars: number;
  readonly runs: number;
}

export interface Folded {
  readonly router: Router;
  readonly chunks: readonly Chunk[];
  readonly maps: readonly KeyMap[];
  readonly reads: number;
  readonly translated: number;
  readonly byLevels: number;
  readonly seated: number;
  readonly walked: number;
  readonly index: Index;
  readonly ids: readonly Ids[];
  readonly splits: number;
  readonly documents: number;
  readonly parts: readonly [number, number, number];
  readonly cycles: number;
  readonly climbed: number;
  readonly directory: Directory;
  readonly slots: readonly Slots[];
  /** {@link Held} */
  readonly valued: Valued;
  readonly values: readonly MarkValues[];
  readonly counts: Counts;
  readonly encoded: ReadonlyMap<Inc, Uint8Array>;
  /** {@link Ahead} */
  readonly kept: number;
  readonly met: number;
}

/** {@link Depth} */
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

/** {@link Ahead} */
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
    const segs = len === 0 ? [] : [new Seg([incElement(inc)], 0, len, text)];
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

const below = (sorted: readonly { readonly id: ItemId }[], id: ItemId): number =>
  point(sorted, (entry) => entry.id.order(id) < 0);

const unpart = (): never => {
  throw new EmbeddedInvariantError("sequence: a re-key's part");
};

export class Fold {
  /** {@link Paged} */
  static readonly RUNS = 256;

  readonly #held = new Hold<Chunk>([]);
  readonly #translated = new Set<Inc>();
  #reads = 0;
  #walked = 0;
  readonly #ids = new Hold<Ids>([]);
  readonly #changed = new Set<Inc>();
  #documents = 0;
  readonly #parts: [number, number, number] = [0, 0, 0];
  #journal: Journal | undefined;
  #last: Journal | undefined;
  #cycles = 0;
  #climbed = 0;
  readonly #owned = new Set<string>();
  readonly #slots = new Hold<Slots>([]);
  readonly #restocked = new Set<Inc>();
  readonly #keyeds: Keyeds;
  /** {@link Holds} */
  readonly #declared: Keyeds | undefined;
  readonly #values = new Hold<MarkValues, Unordered>(new Unordered());
  #named = new Counts();
  #kept = 0;
  #met = 0;
  #applied: Op[] | undefined;
  /** {@link Follow} */
  #whole = false;
  /** {@link Follow} */
  #floored = false;
  /** {@link Framed} */
  #rank: Rank | undefined;
  #op = 0;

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

  /** {@link Framed} */
  ranked(rank: Rank | undefined): void {
    this.#rank = rank;
  }

  chunk(inc: Inc): Chunk {
    let held = this.#held.get(inc);
    if (held === undefined) {
      this.router.rank(inc);
      held = this.#held.take(inc, () => this.#counted(this.reader.read(inc)));
      if (this.content === "marks") this.#named.count(held, -1);
    }
    return Fold.#journaled(this.#journal?.chunks, inc, held);
  }

  static #journaled<K, T extends { clone(): T }>(was: Map<K, T> | undefined, key: K, held: T): T {
    if (was !== undefined && !was.has(key)) was.set(key, held.clone());
    return held;
  }

  holds(inc: Inc): boolean {
    return this.#held.holds(inc);
  }

  #idsSeen(number: Inc): Ids {
    return this.#ids.peek(number, () => this.#counted(this.reader.ids?.(number) ?? unindexed()));
  }

  #slotsSeen(number: Inc): Slots {
    return this.#slots.peek(number, () =>
      this.#counted(this.reader.slots?.(number) ?? unindexed()),
    );
  }

  #entered(id: ItemId): Placed | undefined {
    return this.#idsSeen(this.index.find(id)).get(id);
  }

  placed(id: ItemId): { readonly key: Span; readonly node: Node | undefined } | undefined {
    const entry = this.#entered(id);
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

  /** {@link Depth} */
  view(): View {
    const chunks = this.router.entries.map(({ inc }) =>
      this.#held.peek(inc, () => this.#counted(this.reader.read(inc))),
    );
    const indexed = this.content === "list" || this.content === "tree";
    const ids = (indexed ? this.index.shelves : []).map(({ number }) => this.#idsSeen(number));
    const slots = (this.content === "keyed" ? this.directory.shelves : []).map(({ number }) =>
      this.#slotsSeen(number),
    );
    const values = (this.content === "marks" ? this.valued.shelves : []).map(({ number }) =>
      this.#values.peek(number, () => this.#counted(this.reader.values?.(number) ?? unindexed())),
    );
    return { router: this.router, maps: this.maps, chunks, ids, slots, values };
  }

  /** {@link Held} */
  named(id: number): Value {
    const number = this.valued.find(id) ?? unindexed();
    const values = this.#values.peek(number, () =>
      this.#counted(this.reader.values?.(number) ?? unindexed()),
    );
    return Valued.lookup([values], id);
  }

  /** {@link Held} */
  #painted(key: string, value: Value, pieces: readonly Span[]): number {
    const wanted = Values.encode(value);
    for (const piece of pieces)
      for (const id of this.chunk(incOf(piece.run)).touching(this.router, piece, key))
        if (compareBytes(Values.encode(this.named(id)), wanted) === 0) return id;
    return this.#give(value);
  }

  /** {@link Held} */
  #give(value: Value): number {
    const number = this.valued.shelves[this.valued.shelves.length - 1]?.number ?? unindexed();
    const values = this.#values.take(number, () =>
      this.#counted(this.reader.values?.(number) ?? unindexed()),
    );
    const id = this.valued.give(values.last);
    values.entries.push({ id, refs: 0, value });
    this.#named.given.add(id);
    this.#named.counts.set(id, this.#named.counts.get(id) ?? 0);
    return id;
  }

  stand(inc: Inc, stored: Chunk): void {
    const held = this.holds(inc);
    const chunk = this.chunk(inc);
    if (held || this.content !== "marks") return;
    this.#named.count(chunk, 1);
    this.#named.count(stored, -1);
  }

  get reached(): Inc[] {
    return this.valued.reached(this.#named);
  }

  current(span: Span, names: readonly number[]): Span[] {
    return this.maps.current(
      { run: resolveRun(span.run, names), off: span.off, len: span.len },
      Number.MAX_SAFE_INTEGER,
      this.#translated,
    );
  }

  record(ops: readonly Op[], names: readonly number[]): EmbeddedInadmissibleError | undefined {
    this.#last = undefined;
    this.#owned.clear();
    if (this.#applied !== undefined) this.#applied = [];
    this.#whole = true;
    this.#floored = false;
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
      touched: this.#held.order.length,
      shelved: this.#ids.order.length,
      filed: this.#slots.order.length,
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

  /** {@link Follow} */
  following(): void {
    this.#applied = [];
  }

  /** {@link Follow} */
  get applied(): readonly Op[] {
    return this.#applied ?? [];
  }

  /** {@link Follow} */
  get whole(): boolean {
    return this.#whole;
  }

  /** {@link Follow} */
  get floored(): boolean {
    return this.#floored;
  }

  /** {@link Follow} */
  stands(id: ItemId): boolean {
    let at: ItemId | undefined = id;
    while (at !== undefined) {
      const entry = this.#entered(at);
      if (entry === undefined) return false;
      at = entry.node?.parent;
    }
    return true;
  }

  /** {@link Follow} */
  #pieces(span: Span, names: readonly number[]): Span[] {
    return this.#sent(span, names, this.current(span, names));
  }

  /** {@link Follow} */
  #sent(span: Span, names: readonly number[], pieces: Span[]): Span[] {
    const [piece] = pieces;
    if (
      piece === undefined ||
      pieces.length > 1 ||
      piece.off !== span.off ||
      piece.len !== span.len ||
      !sameRun(piece.run, resolveRun(span.run, names))
    )
      this.#whole = false;
    return pieces;
  }

  revert(): void {
    const last = this.#last;
    this.#last = undefined;
    if (last === undefined)
      throw new EmbeddedInvariantError(
        "sequence: a record put back that the fold holds no journal of",
      );
    this.#revert(last);
  }

  #counted<V>(read: V): V {
    this.#reads += 1;
    return read;
  }

  get #counts(): readonly number[] {
    return [this.#walked, this.#documents, ...this.#parts, this.#cycles, this.#climbed];
  }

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
    this.#held.unwind(journal.touched);
    this.#ids.unwind(journal.shelved);
    this.#slots.unwind(journal.filed);
    const [walked, documents, ids, chunks, maps, cycles, climbed] = journal.counts;
    this.#walked = walked ?? 0;
    this.#documents = documents ?? 0;
    this.#parts[0] = ids ?? 0;
    this.#parts[1] = chunks ?? 0;
    this.#parts[2] = maps ?? 0;
    this.#cycles = cycles ?? 0;
    this.#climbed = climbed ?? 0;
  }

  #stocked(number: Inc): void {
    if (this.#restocked.has(number)) return;
    this.#restocked.add(number);
    this.#journal?.restocked.push(number);
  }

  step(op: Op, names: readonly number[]): void {
    if (this.content === "list") {
      this.#placing(op, names, this.#listed.bind(this));
      return;
    }
    if (this.content === "keyed") {
      this.#keyed(op);
      return;
    }
    if (this.content === "tree") {
      this.#placing(op, names, this.#noded.bind(this));
      return;
    }
    if (this.content !== "text" && this.content !== "marks") unbuilt(this.content);
    switch (op.kind) {
      case "insert": {
        const met: Span[] = [];
        let rest = op.text;
        for (const span of op.spans) {
          const cut = scalarUnit(rest, span.len);
          let from = rest.slice(0, cut);
          rest = rest.slice(cut);
          for (const piece of this.#pieces(span, names)) {
            const at = scalarUnit(from, piece.len);
            const part = from.slice(0, at);
            from = from.slice(at);
            const chunk = this.chunk(incOf(piece.run));
            const ahead = chunk.ahead.chars;
            const stood = chunk.text.chars;
            met.push(...chunk.place(this.router, textSeg(piece.run, piece.off, part)));
            this.#met += ahead - chunk.ahead.chars;
            this.#whole &&= chunk.text.chars - stood === piece.len;
          }
        }
        this.#applied?.push(op);
        if (met.length > 0) this.#applied?.push({ kind: "delete", spans: met });
        return;
      }
      case "delete":
        for (const span of op.spans)
          for (const piece of this.#pieces(span, names)) {
            const chunk = this.chunk(incOf(piece.run));
            const stood = chunk.text.chars;
            this.#walked += chunk.strike(this.router, piece);
            this.#whole &&= stood - chunk.text.chars === piece.len;
          }
        this.#applied?.push(op);
        return;
      case "mark": {
        if (this.content !== "marks")
          throw new EmbeddedInvariantError("sequence: a mark on a container that holds no marks");
        const pieces = op.spans.flatMap((span) => this.#pieces(span, names));
        const id = op.value === undefined ? undefined : this.#painted(op.key, op.value, pieces);
        for (const piece of pieces) {
          const [walked, met] = this.chunk(incOf(piece.run)).paint(this.router, piece, op.key, id);
          this.#walked += walked;
          this.#whole &&= met === piece.len;
        }
        this.#applied?.push(op);
        return;
      }
      case "ahead": {
        if (op.op.kind !== "delete") return unkinded(this.content);
        for (const span of op.op.spans) {
          const named = runAuthor(resolveRun(span.run, names));
          for (const piece of this.#pieces(span, names)) {
            const chunk = this.chunk(incOf(piece.run));
            const author = runAuthor(piece.run);
            const stood = chunk.text.chars;
            if (named === undefined || author === undefined || author.order(named) !== 0) {
              this.#walked += chunk.strike(this.router, piece);
              this.#whole &&= stood - chunk.text.chars === piece.len;
              continue;
            }
            const [walked, kept] = chunk.defer(this.router, piece);
            this.#walked += walked;
            this.#kept += kept;
            this.#whole &&= stood - chunk.text.chars === piece.len;
          }
        }
        this.#applied?.push(op.op);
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

  /** {@link Framed} */
  #keyed(op: Op): void {
    if (op.kind !== "keyed" || op.item !== undefined) return unkinded(this.content);
    const plan = this.#keyeds.plan(op.path, op.edit);
    const rank = this.#rank?.at(this.#op);
    const docs = new Set<Doc>();
    const was = this.#filed(plan.act.name);
    if (this.#admitted(plan, rank, (name) => this.#file(name, docs)[1]))
      this.#act(plan, rank, docs);
    this.#whole &&= Slots.changed(was, this.#filed(plan.act.name));
    this.#applied?.push(op);
    this.#tally(docs);
  }

  #admitted(
    { heads, act }: Plan,
    rank: Rank | undefined,
    slots: (name: Uint8Array) => Slots,
  ): boolean {
    if (rank === undefined) return true;
    for (const name of heads) {
      const slot = slots(name).slot(name);
      if (slot?.strip === true && !rank.admits(slot.floor)) return this.#outranked();
    }
    if (act.kind === "none") return true;
    const floor = slots(act.name).slot(act.name)?.floor;
    if (act.kind === "strip" && !rank.moves(floor)) this.#outranked();
    return this.#admits(rank, floor, act.kind !== "sum");
  }

  /** {@link Follow} */
  #outranked(): false {
    this.#floored = true;
    this.#whole = false;
    return false;
  }

  /** {@link Framed} {@link Follow} */
  #admits(rank: Rank | undefined, floor: Rank | undefined, floors = true): boolean {
    if (rank === undefined) return true;
    if (!rank.admits(floor)) return this.#outranked();
    this.#floored ||= floors && rank.moves(floor);
    return true;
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

  /** {@link Framed} */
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

  /** {@link Follow} */
  #filed(name: Uint8Array): Value | undefined {
    return this.#slotsSeen(this.directory.find(name)).get(name);
  }

  #file(name: Uint8Array, docs: Set<Doc>): [Inc, Slots] {
    const number = this.directory.find(name);
    return [number, this.#slotted(number, docs)];
  }

  #slotted(number: Inc, docs: Set<Doc>): Slots {
    docs.add(`s${number}`);
    const slots = this.#slots.take(number, () =>
      this.#counted(this.reader.slots?.(number) ?? unindexed()),
    );
    return Fold.#journaled(this.#journal?.slots, number, slots);
  }

  #restock(
    bound: Bound,
    next: Next,
    version: number,
    encoded: Map<Inc, Uint8Array>,
  ): [Slots[], number] {
    const queue = this.#slots.order.filter((number) => this.#restocked.has(number));
    this.#slots.order = [];
    const out: Slots[] = [];
    let splits = 0;
    const seats = new Seats<Uint8Array>();
    for (let number = queue.pop(); number !== undefined; number = queue.pop()) {
      const slots = this.#slots.get(number);
      if (slots === undefined) continue;
      this.#slots.remove(number);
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
        this.#slots.insert(next.inc, new Slots(next.inc, half));
        this.#slots.insert(number, slots);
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

  /** {@link Last} */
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

  #keepMove(id: ItemId, span: Span, parent: Hung, names: readonly number[], docs: Set<Doc>): void {
    const pieces = this.#translate(span, names, docs);
    const to = pieces[0];
    if (to === undefined || pieces.length !== 1) return unkeyed();
    this.#keep(id, { kind: "move", run: to.run, off: to.off, parent }, docs);
  }

  #translate(span: Span, names: readonly number[], docs: Set<Doc>): Span[] {
    const read = new Set<Inc>();
    const pieces = this.maps.current(
      { run: resolveRun(span.run, names), off: span.off, len: span.len },
      Number.MAX_SAFE_INTEGER,
      read,
    );
    for (const inc of read) {
      docs.add(`m${inc}`);
      this.#translated.add(inc);
    }
    return pieces;
  }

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
    const ids = this.#ids.take(number, () =>
      this.#counted(this.reader.ids?.(number) ?? unindexed()),
    );
    return Fold.#journaled(this.#journal?.ids, number, ids);
  }

  #locate(id: ItemId, docs: Set<Doc>): Span | undefined {
    const placed = this.#shelf(id, docs).get(id);
    if (placed === undefined) return undefined;
    const pieces = this.#translate({ run: placed.run, off: placed.off, len: 1 }, [], docs);
    const key = pieces[0];
    if (key === undefined || pieces.length !== 1) return unkeyed();
    if (!sameRun(key.run, placed.run) || key.off !== placed.off)
      this.#entry(id, docs).set({ ...placed, run: key.run, off: key.off });
    const inc = incOf(key.run);
    docs.add(`c${inc}`);
    this.chunk(inc);
    return key;
  }

  /** {@link Last} */
  #moved(id: ItemId, span: Span, names: readonly number[], docs: Set<Doc>): boolean {
    const rank = this.#rank?.at(this.#op);
    const key = this.#locate(id, docs);
    if (key === undefined) return false;
    const floor = this.#entry(id, docs).get(id)?.floor;
    if (!this.#admits(rank, floor)) return false;
    const pieces = this.#sent(span, names, this.#translate(span, names, docs));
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

  /** {@link Once} {@link Ahead} */
  #put(
    spans: readonly Span[],
    items: readonly Item[],
    names: readonly number[],
    node: Node | undefined,
    docs: Set<Doc>,
  ): boolean {
    const out: ItemId[] = [];
    const met = this.#met;
    let next = 0;
    for (const span of spans)
      for (const piece of this.#sent(span, names, this.#translate(span, names, docs))) {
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
    return this.#met === met && out.length === items.length;
  }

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

  /** {@link Follow} */
  #placing(
    op: Op,
    names: readonly number[],
    run: (op: Op, names: readonly number[], docs: Set<Doc>) => boolean,
  ): void {
    const docs = new Set<Doc>();
    const inner = op.kind === "ahead" ? op.op : undefined;
    const holds = (id: ItemId): boolean => this.#shelf(id, docs).get(id) !== undefined;
    const met =
      (inner?.kind === "drop" || inner?.kind === "move" || inner?.kind === "hang") &&
      holds(inner.id.resolved(names));
    const ran = met ? inner : op;
    if (inner?.kind === "drop" && !met) {
      this.#keep(inner.id.resolved(names), { kind: "drop" }, docs);
      this.#whole = false;
    } else this.#whole = run(ran, names, docs) && this.#whole;
    this.#applied?.push(ran);
    this.#tally(docs);
  }

  #listed(op: Op, names: readonly number[], docs: Set<Doc>): boolean {
    switch (op.kind) {
      case "put":
        return this.#put(op.spans, op.items, names, undefined, docs);
      case "drop":
        return this.#dropped(op.id.resolved(names), docs);
      case "move": {
        const [span, ...rest] = op.spans;
        if (span === undefined || rest.length > 0) return unkeyed();
        return this.#moved(op.id.resolved(names), span, names, docs);
      }
      case "set":
        return this.#assigned(op.id.resolved(names), op.key, op.value, docs);
      case "keyed":
        if (op.item === undefined) return unkinded(this.content);
        return this.#within(op.item.resolved(names), op.path, op.edit, docs);
      case "ahead": {
        const inner = op.op;
        if (inner.kind !== "move") return unkinded(this.content);
        const [span, ...rest] = inner.spans;
        if (span === undefined || rest.length > 0) return unkeyed();
        this.#keepMove(inner.id.resolved(names), span, { kind: "list" }, names, docs);
        return false;
      }
      default:
        return unkinded(this.content);
    }
  }

  /** {@link Last} */
  #assigned(id: ItemId, key: string, value: Value | undefined, docs: Set<Doc>): boolean {
    const at = this.#locate(id, docs);
    if (at === undefined) return false;
    const rank = this.#rank?.at(this.#op);
    if (rank !== undefined) {
      const ids = this.#entry(id, docs);
      const floor = ids.assigned(id, key);
      if (!this.#admits(rank, floor)) return false;
      if (rank.moves(floor)) ids.assign(id, key, rank);
    }
    const item = (this.#held.get(incOf(at.run)) ?? unread()).item(this.router, at);
    if (item === undefined) return false;
    const was = valueField(item.value, key);
    item.value = Fold.assign(item.value, key, value);
    return Slots.changed(was, value);
  }

  /** {@link Holds} {@link Framed} */
  #within(id: ItemId, path: readonly string[], edit: Edit, docs: Set<Doc>): boolean {
    const at = this.#locate(id, docs);
    if (at === undefined) return false;
    const plan = (this.#declared ?? unkinded(this.content)).plan(path, edit);
    const rank = this.#rank?.at(this.#op);
    const item = (this.#held.get(incOf(at.run)) ?? unread()).item(this.router, at);
    if (item === undefined) return false;
    const slots = (item.keyed ??= new Slots(0));
    const was = slots.get(plan.act.name);
    if (this.#admitted(plan, rank, () => slots)) Fold.#apply(slots, plan, rank);
    return Slots.changed(was, slots.get(plan.act.name));
  }

  static #apply(slots: Slots, plan: Plan, rank: Rank | undefined): void {
    const act = plan.act;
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

  #tally(docs: Set<Doc>): void {
    this.#documents += docs.size + 1;
    for (const doc of docs)
      this.#parts[doc[0] === "i" ? 0 : doc[0] === "c" || doc[0] === "s" ? 1 : 2] += 1;
  }

  #noded(op: Op, names: readonly number[], docs: Set<Doc>): boolean {
    switch (op.kind) {
      case "nest": {
        const parent = op.parent?.resolved(names);
        return (
          this.#standing(parent, docs) &&
          this.#put(op.spans, op.items, names, new Node(parent), docs)
        );
      }
      case "hang": {
        const id = op.id.resolved(names);
        const span = op.spans[0] ?? unkeyed();
        return this.#hang(id, op.parent?.resolved(names), span, names, docs);
      }
      case "drop":
        return this.#prune(op.id.resolved(names), docs);
      case "ahead": {
        const inner = op.op;
        if (inner.kind !== "hang") return unkinded(this.content);
        const parent = inner.parent?.resolved(names);
        this.#keepMove(
          inner.id.resolved(names),
          inner.spans[0] ?? unkeyed(),
          parent === undefined ? { kind: "root" } : { kind: "under", id: parent },
          names,
          docs,
        );
        return false;
      }
      case "set": {
        const id = op.id.resolved(names);
        return (
          this.#climb(id, undefined, docs) !== undefined &&
          this.#assigned(id, op.key, op.value, docs)
        );
      }
      case "keyed": {
        if (op.item === undefined) return unkinded(this.content);
        const id = op.item.resolved(names);
        return (
          this.#climb(id, undefined, docs) !== undefined && this.#within(id, op.path, op.edit, docs)
        );
      }
      default:
        return unkinded(this.content);
    }
  }

  #standing(parent: ItemId | undefined, docs: Set<Doc>): boolean {
    return parent === undefined || this.#climb(parent, undefined, docs) !== undefined;
  }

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

  #hang(
    id: ItemId,
    parent: ItemId | undefined,
    span: Span,
    names: readonly number[],
    docs: Set<Doc>,
  ): boolean {
    if (this.#climb(id, undefined, docs) === undefined) return false;
    if (parent !== undefined) {
      const under = this.#climb(parent, id, docs);
      if (under === undefined) return false;
      if (under) {
        this.#cycles += 1;
        return false;
      }
    }
    if (!this.#moved(id, span, names, docs)) return false;
    const moved = this.#entry(id, docs).get(id)?.node;
    if (moved !== undefined) moved.parent = parent;
    return true;
  }

  #prune(id: ItemId, docs: Set<Doc>): boolean {
    const stands = this.#climb(id, undefined, docs) !== undefined;
    this.#owned.clear();
    return stands && this.#dropped(id, docs);
  }

  #dropped(id: ItemId, docs: Set<Doc>): boolean {
    const key = this.#locate(id, docs);
    if (key === undefined) return false;
    (this.#held.get(incOf(key.run)) ?? unread()).take(this.router, key);
    this.#entry(id, docs).remove(id);
    return true;
  }

  static assign(this: void, object: Value, key: string, value: Value | undefined): Value {
    const fields = valueObject(object);
    if (fields === undefined)
      throw new EmbeddedInvariantError("sequence: a set on an item that is not an object");
    const out: Record<string, Value> = {};
    for (const [name, held] of Object.entries(fields))
      if (name !== key && held !== undefined) out[name] = held;
    if (value !== undefined) out[key] = value;
    return out;
  }

  finish(bound: Bound, next: Next, version: number): Folded {
    this.#last = undefined;
    const queue = this.#held.order;
    this.#held.order = [];
    const chunks: Chunk[] = [];
    const maps: KeyMap[] = [];
    let byLevels = 0;
    const seats = new Map<Inc, Entry[]>();
    const encoded = new Map<Inc, Uint8Array>();
    for (let inc = queue.pop(); inc !== undefined; inc = queue.pop()) {
      const chunk = this.#held.get(inc);
      if (chunk === undefined) continue;
      this.#held.remove(inc);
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
        this.#held.insert(each.inc, each);
      }
    }
    const seated = this.router.seat(seats);
    this.#rekeyed(maps);
    const shelved = this.#ids.order.filter((number) => this.#changed.has(number));
    this.#ids.order = [];
    const [ids, shelvedSplits] = Fold.shelve(
      this.index,
      this.#ids.held,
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
    const values = [...this.#values.held.values()].sort((a, b) => a.number - b.number);
    this.#values.held.clear();
    this.#values.seen.clear();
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

  #rekeyed(made: readonly KeyMap[]): void {
    if (made.length === 0) return;
    const maps = new KeyMaps();
    for (const map of made) maps.insert(map);
    const replaced = new Set(made.map((map) => map.inc));
    for (const number of this.#ids.order) {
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

  static alone(this: void, router: Router, chunks: readonly Chunk[]): Views {
    const view: View = { router, maps: new KeyMaps(), chunks, ids: [], slots: [], values: [] };
    return {
      view: (address) => {
        if (address.length > 0)
          throw new EmbeddedInvariantError("sequence: a nested container of a field of one");
        return view;
      },
    };
  }

  /** {@link Composed} */
  static addresses(this: void, kind: Kind): Address[] {
    const out: Address[] = [[]];
    Fold.#nested(kind, [], out);
    return out;
  }

  /** {@link Composed} */
  static contained(this: void, declared: Kind): Address[] {
    const out: Address[] = [];
    Fold.#nested(declared, [], out);
    return out;
  }

  /** {@link Composed} */
  static items(
    this: void,
    declared: Kind,
    address: Address,
    written: readonly Value[],
    news: readonly (readonly [ItemId, Value])[],
    views: Views,
    author: Author,
    tie: Tie,
    counter: Counter,
    out: Edited[],
  ): void {
    new Inner(declared, address).diff(written, news, views, author, tie, counter, out);
  }

  /** {@link Composed} */
  static segment(this: void, id: ItemId): string {
    return `$${id.text}`;
  }

  /** {@link Composed} */
  static named(this: void, address: Address, names: readonly number[]): Address | undefined {
    let out: string[] | undefined;
    for (const [at, key] of address.entries()) {
      const id = key.startsWith("$") ? ItemId.decode(key.slice(1)) : undefined;
      if (id === undefined || typeof id.author.who === "number") continue;
      out ??= [...address];
      out[at] = Fold.segment(id.resolved(names));
    }
    return out;
  }

  /** {@link Composed} */
  static empty(this: void): View {
    return {
      router: new Router([{ inc: FIRST, version: 0, chars: 0 }]),
      maps: new KeyMaps(),
      chunks: [new Chunk(FIRST, new Text())],
      ids: [],
      slots: [],
      values: [],
    };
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

  /** {@link Unwritten} {@link Omitted} */
  static render(this: void, kind: Kind, views: Views): Value {
    return Fold.placed(kind, (address, inner) =>
      Fold.value(inner, views.view(address), [address, views]),
    );
  }

  static placed(this: void, kind: Kind, value: (address: Address, kind: Kind) => Value): Value {
    let root = value([], kind);
    for (const address of Fold.addresses(kind).slice(1)) {
      const inner = Fold.at(kind, address);
      const held = value(address, inner);
      const shown = !equalValues(held, emptyValue(inner));
      root = Fold.#lodged(root, address, 0, held, shown) ?? root;
    }
    return root;
  }

  static listed(this: void, kind: Kind, chunks: readonly Chunk[]): Value[] {
    if (kind.kind !== "list")
      throw new EmbeddedInvariantError("sequence: a list's items of no list");
    const identity = Fold.#identity(kind.item);
    return renderList(chunks).map((item) =>
      identity === "value" ? item.value : Fold.#shown(item, undefined, kind.item),
    );
  }

  static node(this: void, item: Item, parent: ItemId | undefined, declared: Kind): Value {
    return Fold.#shown(item, parent, declared);
  }

  static at(this: void, kind: Kind, address: Address): Kind {
    let at: Kind | undefined = kind;
    for (const key of address) at = at === undefined ? undefined : fieldKind(at, key);
    if (at === undefined) throw new EmbeddedInvariantError("sequence: an address its kind lacks");
    return at;
  }

  static #lodged(
    at: Value | undefined,
    path: Address,
    depth: number,
    value: Value,
    shown: boolean,
  ): Value | undefined {
    const key = path[depth] ?? "";
    const fields = valueObject(at);
    if (at !== undefined && fields === undefined)
      throw new EmbeddedInvariantError("sequence: a nested container under a value not a map");
    const held = fields?.[key];
    if (depth + 1 === path.length)
      return held !== undefined || shown ? { ...fields, [key]: value } : at;
    const child = Fold.#lodged(held, path, depth + 1, value, shown);
    return child === undefined || child === held ? at : { ...fields, [key]: child };
  }

  static reached(this: void, written: Value, path: Address): Value | undefined {
    let at: Value | undefined = written;
    for (const key of path) at = valueField(at, key);
    return at;
  }

  /** {@link Opaque} */
  static value(this: void, kind: Kind, view: View, at?: readonly [Address, Views]): Value {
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
      case "list": {
        if (at === undefined) return Fold.listed(kind, view.chunks);
        const identity = Fold.#identity(kind.item);
        const inner = new Inner(kind.item, at[0]);
        return renderList(view.chunks).map((item) =>
          identity === "value" ? item.value : inner.shown(item, undefined, at[1]),
        );
      }
      case "tree": {
        Fold.#identity(kind.item);
        const inner = at === undefined ? undefined : new Inner(kind.item, at[0]);
        return renderTree(view.chunks, view.ids).map((node) =>
          inner === undefined || at === undefined
            ? Fold.#shown(node.item, node.parent, kind.item)
            : inner.shown(node.item, node.parent, at[1]),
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

  /** {@link Plain} */
  static #identity(item: Kind): Identity {
    if (item.kind === "value") return "value";
    if (keyedItem(item)) return "id";
    throw new EmbeddedInvariantError(
      "sequence: a list or tree nested in a list item or tree node: the chunk core keys none",
    );
  }

  static shown(this: void, item: Item, parent: ItemId | undefined, declared: Kind): Value {
    return Fold.#shown(item, parent, declared);
  }

  static lodged(this: void, at: Value, path: Address, value: Value, shown: boolean): Value {
    return Fold.#lodged(at, path, 0, value, shown) ?? at;
  }

  static #shown(item: Item, parent: ItemId | undefined, declared: Kind): Value {
    const fields = valueObject(item.value);
    if (fields === undefined)
      throw new EmbeddedInvariantError("sequence: an object list's item that is not an object");
    const out: Record<string, Value> = {};
    for (const [key, value] of Object.entries(fields)) if (value !== undefined) out[key] = value;
    const nested =
      item.keyed === undefined ? undefined : valueObject(new Keyeds(declared).render([item.keyed]));
    for (const [key, value] of Object.entries(nested ?? {}))
      if (value !== undefined) out[key] = value;
    out._id = item.id.text;
    if (parent !== undefined) out.parent = parent.text;
    return out;
  }

  /** {@link Born} */
  static reserve(this: void, kind: Kind, value: Value): number {
    let index = 0;
    for (const address of Fold.addresses(kind)) {
      const inner = Fold.at(kind, address).kind;
      const items = address.length === 0 ? value : Fold.reached(value, address);
      if ((inner !== "list" && inner !== "tree") || !Array.isArray(items)) continue;
      for (const item of items) {
        const named = valueField(item, "_id");
        const who = typeof named === "string" ? ItemId.decode(named)?.author.who : undefined;
        if (typeof who === "number" && who + 1 < DICTIONARY) index = Math.max(index, who + 1);
      }
    }
    return index;
  }

  /** {@link Born} */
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
          : (Fold.reached(written, address) ?? emptyValue(inner) ?? null);
      const view = views.view(address);
      const news: [ItemId, Value][] = [];
      const ops = Fold.ops(inner, view, now, author, tie, counter, born, news);
      if (ops.length > 0) out.push({ address, ops });
      if ((inner.kind === "list" || inner.kind === "tree") && Array.isArray(now))
        new Inner(inner.item, address).diff(now, news, views, author, tie, counter, out);
    }
    return out;
  }

  /** {@link Diff} */
  static ops(
    kind: Kind,
    view: View,
    written: Value,
    author: Author,
    tie: Tie,
    counter: Counter,
    born = false,
    news: [ItemId, Value][] = [],
    cut?: readonly Window[],
  ): Op[] {
    switch (kind.kind) {
      case "text": {
        if (typeof written !== "string")
          throw new EmbeddedInvalidArgumentError("a text's value is a string");
        return Fold.#text(Fold.#joined(view), written, author, tie, counter, view.router, cut)[0];
      }
      case "rich": {
        const [text, marks] = Marks.written(written);
        const joined = Fold.#joined(view);
        const [ops, frame] = Fold.#text(joined, text, author, tie, counter, view.router);
        return [...ops, ...Marks.diff(joined, view.chunks, view.values, frame, marks)];
      }
      case "list": {
        const identity = Fold.#identity(kind.item);
        const items = Fold.#items(written, "a list's value is an array");
        return diffList(
          view.chunks,
          items,
          identity,
          author,
          tie,
          counter,
          view.router,
          born,
          kind.item,
          news,
        );
      }
      case "tree": {
        Fold.#identity(kind.item);
        const items = Fold.#items(written, "a tree's value is an array");
        return diffTree(view, items, author, tie, counter, born, kind.item, news);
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

  /** {@link Diff} */
  static #text(
    view: Text,
    written: string,
    author: Author,
    tie: Tie,
    counter: Counter,
    router: Router,
    cut?: readonly Window[],
  ): [Op[], Frame] {
    const base = view.segs.flatMap((seg) => Array.from(seg.text));
    const now = Array.from(written);
    const [spans, inserts, cuts]: [Span[], Op[], (readonly [Window, Span | undefined])[]] = [
      [],
      [],
      [],
    ];
    for (const window of cut ?? windows(base, now)) {
      spans.push(...view.spans(window.from, window.to));
      let inserted: Span | undefined;
      if (window.len > 0) {
        const left = window.from > 0 ? view.at(window.from - 1) : undefined;
        const right = view.at(window.to);
        const { run, off } = mintRun(
          left === undefined ? undefined : Key.char(left.run, left.off),
          right === undefined ? undefined : Key.char(right.run, right.off),
          window.len,
          author,
          tie,
          counter,
          router,
        );
        inserted = { run, off, len: window.len };
        inserts.push({
          kind: "insert",
          spans: [inserted],
          text: now.slice(window.at, window.at + window.len).join(""),
        });
      }
      cuts.push([window, inserted]);
    }
    const ops: Op[] = spans.length > 0 ? [{ kind: "delete", spans }, ...inserts] : inserts;
    return [ops, new Windows(base.length, now.length, cuts)];
  }
}

/** {@link Composed} */
class Inner {
  readonly #contained: Address[];

  constructor(
    readonly declared: Kind,
    readonly address: Address,
  ) {
    this.#contained = Fold.contained(declared);
  }

  at(id: ItemId, path: Address): Address {
    return [...this.address, Fold.segment(id), ...path];
  }

  /** {@link Composed} */
  shown(item: Item, parent: ItemId | undefined, views: Views): Value {
    let out = Fold.shown(item, parent, this.declared);
    for (const path of this.#contained) {
      const inner = Fold.at(this.declared, path);
      const address = this.at(item.id, path);
      const value = Fold.value(inner, views.view(address), [address, views]);
      out = Fold.lodged(out, path, value, true);
    }
    return out;
  }

  /** {@link Composed} */
  diff(
    written: readonly Value[],
    news: readonly (readonly [ItemId, Value])[],
    views: Views,
    author: Author,
    tie: Tie,
    counter: Counter,
    out: Edited[],
  ): void {
    if (this.#contained.length === 0) return;
    const placed = new Map<Value, ItemId>();
    for (const [id, value] of news) if (!placed.has(value)) placed.set(value, id);
    for (const each of written) {
      const fresh = placed.get(each);
      const named = valueField(each, "_id");
      const id = fresh ?? (typeof named === "string" ? ItemId.decode(named) : undefined);
      if (id === undefined)
        throw new EmbeddedInvariantError("sequence: a held item written without its _id");
      for (const path of this.#contained) {
        const inner = Fold.at(this.declared, path);
        const now = Fold.reached(each, path) ?? emptyValue(inner) ?? null;
        const address = this.at(id, path);
        const view = fresh === undefined ? views.view(address) : Fold.empty();
        const ops = Fold.ops(inner, view, now, author, tie, counter);
        if (ops.length > 0) out.push({ address, ops });
      }
    }
  }
}
