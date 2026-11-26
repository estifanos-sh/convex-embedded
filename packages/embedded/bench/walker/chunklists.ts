/**
 * The TypeScript half of the lists' parity (`crates/bench-merge/src/merge/chunk/lists.rs` is the Rust
 * half, the same harness): a deployment folding rows of list ops into a router of key chunks under
 * an id index, and devices that author every change as a whole-array write, diffed against their
 * view into puts, drops, moves and sets. The oracle reads each item's identity, carried in its
 * value: each live item once, at the key of its last committed placement, with its last committed
 * value. A reset mints every id again; a device's unsent write naming an id read before it is
 * refused when replayed. The `key` control routes a drop, a move and a set by the key their author
 * saw, and must fail. Every line must match the Rust core's.
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { Reader } from "../../src/lib/reader";
import { Writer as Bytes } from "../../src/lib/writer";
import type { Writer } from "../../src/sequence/id";
import { Chunk } from "../../src/sequence/chunk/codec";
import { type Bound, type Chunks, Fold, type Next } from "../../src/sequence/chunk/fold";
import { Ids, Index, type Item, ItemId } from "../../src/sequence/chunk/items";
import { Author, Element, type Inc, OWN, type Run, Runs } from "../../src/sequence/chunk/key";
import { type Identity, List, type Written } from "../../src/sequence/chunk/list";
import { KeyMaps } from "../../src/sequence/chunk/map";
import type { Counter } from "../../src/sequence/chunk/mint";
import { type Op, Row } from "../../src/sequence/chunk/op";
import { Router } from "../../src/sequence/chunk/router";
import { type Fields, Values } from "../../src/sequence/values";
import { Writers } from "../../src/sequence/chunk/writers";
import { Seg, type Span, Text } from "../../src/sequence/chunk/text";
import { Random, writer } from "./chunk";

type Routing = "none" | "key";

export class Store implements Chunks {
  readonly chunks = new Map<Inc, Chunk>();
  readonly shelves = new Map<Inc, Ids>();

  read(inc: Inc): Chunk {
    const chunk = this.chunks.get(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`chunk ${inc}`);
    return chunk.clone();
  }

  ids(number: Inc): Ids {
    const ids = this.shelves.get(number);
    if (ids === undefined) throw new EmbeddedInvariantError(`index chunk ${number}`);
    return ids.clone();
  }
}

/** The deployment's author: the seeding writer, index 0 of every dictionary. */
export const DEPLOYMENT = Author.deployment(0);
export const seeder = (): Writer => writer(0);

export const fnv = (hash: number, bytes: Uint8Array): number => {
  let out = hash;
  for (const byte of bytes) out = Math.imul(out ^ byte, 0x01000193) >>> 0;
  return out;
};

const ratio = (n: number, d: number): number => Math.round((n / Math.max(d, 1)) * 100) / 100;

/** An item's value: its identity `n`, two keys a write sets on its own, `a` and `b`, and `p`
 * padded to `pad` chars. */
const valued = (identity: number, pad: number): Value => ({
  a: 0,
  b: 0,
  n: identity,
  p: "-".repeat(pad),
});

const objectOf = (value: Value): Fields | undefined => Values.object(value);

const identity = (value: Value): number | undefined => {
  const n = objectOf(value)?.n;
  return typeof n === "number" ? n : undefined;
};

/** The values a set writes, `-0` beside `0` and NaN among them, which only their bytes tell
 * apart (docs/spec/fields/kinds.yaml, Diff). */
const PALETTE: readonly number[] = [0, -0, Number.NaN, 1.5, 2.5];

/** A list of plain values: duplicates, floats, `-0` and NaN. */
const PLAIN: readonly number[] = [1, 2, 2, -0, 0, Number.NaN];

const spelled = (value: Value): Uint8Array => {
  const out = new Bytes();
  out.value(value);
  return out.finish();
};

export const sameBytes = (a: Uint8Array, b: Uint8Array): boolean =>
  a.length === b.length && a.every((byte, index) => byte === b[index]);

export const same = (a: Value, b: Value): boolean => sameBytes(spelled(a), spelled(b));

/** One key a write set on an item it read, as its author meant it: what the oracle applies. */
type Intent = readonly [ItemId, "a" | "b", Value];

const sameSpan = (a: Span, b: Span): boolean =>
  Runs.equal(a.run, b.run) && a.off === b.off && a.len === b.len;

interface Rec {
  readonly id: number;
  readonly writer: Writer;
  readonly ops: readonly Op[];
  /** Each op's item's key as its author saw it, for the control. */
  readonly seen: readonly (Span | undefined)[];
  /** The whole array it was diffed from, replayed after a reset. */
  readonly written: readonly Written[];
  /** The keys it set on items it read. */
  readonly intent: readonly Intent[];
  sent: boolean;
}

/** The control's fold of a drop, a move or a set: at the key its author saw. */
const byKey = (fold: Fold, op: Op, seen: Span | undefined, own: number, fresh: Counter): void => {
  if (seen === undefined) return;
  const router = fold.router;
  for (const piece of fold.current(seen, [own])) {
    const first = piece.run[0];
    if (first?.kind !== "inc" || !router.holds(first.inc)) continue;
    const chunk = fold.chunk(first.inc);
    if (op.kind === "set") {
      const item = chunk.item(router, piece);
      if (item !== undefined && objectOf(item.value) !== undefined)
        item.value = Fold.assign(item.value, op.key, op.value);
    } else if (op.kind === "move") {
      const item = chunk.take(router, piece);
      if (item === undefined) continue;
      const [span] = op.spans;
      if (span === undefined) continue;
      for (const to of fold.current(span, [own])) {
        const into = to.run[0];
        if (into?.kind !== "inc") continue;
        const id = new ItemId(Author.deployment(own), fresh.next++);
        fold
          .chunk(into.inc)
          .put(router, new Seg(to.run, to.off, 1, ""), [{ id, value: item.value }]);
      }
    } else chunk.take(router, piece);
  }
};

/** A list on the deployment: its router, key chunks, maps and id index. */
class Field {
  router: Router;
  readonly store = new Store();
  readonly maps = new KeyMaps();
  index: Index;
  readonly next: Next;
  version = 1;
  /** The deployment author's counter, which a reset's ids advance. */
  readonly reminted: Counter = { next: 0 };
  rekeys = 0;
  splits = 0;
  documents = 0;
  ops = 0;

  constructor(
    values: readonly Value[],
    per: number,
    readonly bound: Bound,
    readonly routing: Routing,
  ) {
    const chunks: Chunk[] = [];
    for (let at = 0; at * per < values.length; at++) {
      const group = values.slice(at * per, (at + 1) * per);
      const inc = at + 1;
      const items: Item[] = group.map((value) => ({ id: new ItemId(DEPLOYMENT, 0), value }));
      chunks.push(
        Chunk.list(inc, new Text([new Seg([Element.inc(inc)], 0, group.length, "")]), items),
      );
    }
    if (chunks.length === 0) chunks.push(Chunk.list(1, new Text(), []));
    this.next = { inc: chunks.length };
    const [index, ids] = List.remint(chunks, DEPLOYMENT, this.reminted, bound, this.next, 0);
    this.index = index;
    this.router = new Router(
      chunks.map((chunk) => ({ inc: chunk.inc, version: 0, chars: chunk.text.chars })),
    );
    for (const chunk of chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const each of ids) this.store.shelves.set(each.number, each);
  }

  /** One fold over records in commit order, each by its writer of index `own`. */
  fold(records: readonly (readonly [number, Rec])[], fresh: Counter): void {
    const fold = new Fold("list", this.router.clone(), this.maps, this.store, this.index.clone());
    for (const [own, rec] of records)
      rec.ops.forEach((op, at) => {
        this.ops += 1;
        const routed = op.kind === "drop" || op.kind === "move" || op.kind === "set";
        if (this.routing === "none" || !routed) fold.step(op, [own]);
        else byKey(fold, op, rec.seen[at], own, fresh);
      });
    const folded = fold.finish(this.bound, this.next, this.version);
    this.rekeys += folded.maps.length;
    this.splits += folded.splits;
    this.documents += folded.documents;
    for (const chunk of folded.chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const map of folded.maps) {
      this.store.chunks.delete(map.inc);
      this.maps.insert(map);
    }
    for (const ids of folded.ids) this.store.shelves.set(ids.number, ids);
    this.index = folded.index;
    this.router = folded.router;
    this.version += 1;
  }

  chunks(): Chunk[] {
    const out: Chunk[] = [];
    for (const entry of this.router.entries) {
      const chunk = this.store.chunks.get(entry.inc);
      if (chunk !== undefined) out.push(chunk);
    }
    return out;
  }

  /** Every chunk in router order, as one. */
  head(): Chunk {
    const segs: Seg[] = [];
    const items: Item[] = [];
    for (const chunk of this.chunks()) {
      for (const seg of chunk.text.segs) segs.push(new Seg(seg.run, seg.off, seg.len, seg.text));
      for (const item of chunk.items ?? []) items.push({ id: item.id, value: item.value });
    }
    return Chunk.list(0, new Text(segs), items);
  }

  /** docs/spec/sync/reset.md, Ids */
  reset(): void {
    const chunks = this.chunks().map((chunk) => chunk.clone());
    const [index, ids] = List.remint(
      chunks,
      DEPLOYMENT,
      this.reminted,
      this.bound,
      this.next,
      this.version,
    );
    for (const chunk of chunks) this.store.chunks.set(chunk.inc, chunk);
    this.store.shelves.clear();
    for (const each of ids) this.store.shelves.set(each.number, each);
    this.index = index;
    this.version += 1;
  }

  /** Every chunk, index chunk and the directory read back from their bytes to the same bytes. */
  reread(): void {
    for (const chunk of this.chunks()) {
      const bytes = chunk.encode();
      if (!sameBytes(Chunk.decodeList(bytes, chunk.inc).encode(), bytes))
        throw new EmbeddedInvariantError(`chunk ${chunk.inc} read back apart`);
    }
    for (const shelf of this.index.shelves) {
      const ids = this.store.shelves.get(shelf.number);
      if (ids === undefined) continue;
      const bytes = ids.encode();
      if (!sameBytes(Ids.decode(bytes, shelf.number).encode(), bytes))
        throw new EmbeddedInvariantError(`index chunk ${shelf.number} read back apart`);
    }
    const out = new Bytes();
    this.index.write(out);
    const bytes = out.finish();
    const reader = new Reader(bytes);
    const again = new Bytes();
    Index.read(reader).write(again);
    reader.finish();
    if (!sameBytes(again.finish(), bytes))
      throw new EmbeddedInvariantError("the id index's directory read back apart");
  }

  /** The router's, the directory's, every chunk's and every index chunk's bytes, FNV-1a, for the
   * ports to compare: the chunk bytes and the index bytes. */
  digest(hash: { value: number }): [number, number] {
    const out = new Bytes();
    this.router.write(out);
    this.index.write(out);
    hash.value = fnv(hash.value, out.finish());
    let [chunks, index] = [0, 0];
    for (const chunk of this.chunks()) {
      const encoded = chunk.encode();
      chunks += encoded.length;
      hash.value = fnv(hash.value, encoded);
    }
    for (const shelf of this.index.shelves) {
      const ids = this.store.shelves.get(shelf.number);
      if (ids === undefined) continue;
      const encoded = ids.encode();
      index += encoded.length;
      hash.value = fnv(hash.value, encoded);
    }
    return [chunks, index];
  }
}

interface Faults {
  dup: number;
  lost: number;
  extra: number;
  misplaced: number;
  wrong: number;
}

const faultless = (): Faults => ({ dup: 0, lost: 0, extra: 0, misplaced: 0, wrong: 0 });

const bad = (f: Faults): boolean => f.dup + f.lost + f.extra + f.misplaced + f.wrong > 0;

/** Each live item's last committed key, and its value with each key as last committed, by id. */
class Oracle {
  readonly alive = new Map<string, [Run, number, Value]>();
  /** Ops whose item the list did not hold when they folded. */
  absent = 0;

  seed(field: Field): void {
    for (const [key, item] of List.keyed([field.head()]))
      this.alive.set(item.id.name, [key.run, key.off, item.value]);
  }

  apply(op: Op, own: number): void {
    switch (op.kind) {
      case "put": {
        let next = 0;
        for (const span of op.spans) {
          const run = Runs.resolve(span.run, [own]);
          for (let at = 0; at < span.len; at++) {
            const item = op.items[next++];
            if (item === undefined) break;
            this.alive.set(item.id.resolved([own]).name, [run, span.off + at, item.value]);
          }
        }
        return;
      }
      case "drop":
        if (!this.alive.delete(op.id.resolved([own]).name)) this.absent += 1;
        return;
      case "move": {
        const entry = this.alive.get(op.id.resolved([own]).name);
        const [span] = op.spans;
        if (entry === undefined) this.absent += 1;
        else if (span !== undefined) {
          entry[0] = Runs.resolve(span.run, [own]);
          entry[1] = span.off;
        }
        return;
      }
      case "set":
        if (!this.alive.has(op.id.resolved([own]).name)) this.absent += 1;
        return;
      default:
    }
  }

  /** A record's sets, per key, on the items still live. */
  intend(intent: readonly Intent[], own: number): void {
    for (const [id, key, value] of intent) {
      const entry = this.alive.get(id.resolved([own]).name);
      const object = entry === undefined ? undefined : objectOf(entry[2]);
      if (entry !== undefined && object !== undefined) entry[2] = { ...object, [key]: value };
    }
  }

  check(field: Field): Faults {
    const faults = faultless();
    const seen = new Set<string>();
    const identities = new Set<number>();
    for (const [key, item] of List.keyed([field.head()])) {
      if (seen.has(item.id.name)) {
        faults.dup += 1;
        continue;
      }
      seen.add(item.id.name);
      const id = identity(item.value);
      if (id !== undefined) {
        if (identities.has(id)) {
          faults.dup += 1;
          continue;
        }
        identities.add(id);
      }
      const held = this.alive.get(item.id.name);
      if (held === undefined) {
        faults.extra += 1;
        continue;
      }
      const [run, off, value] = held;
      const expected = field.maps.current({ run, off, len: 1 }, Number.MAX_SAFE_INTEGER, new Set());
      const only = expected[0];
      if (expected.length !== 1 || only === undefined || !sameSpan(only, key))
        faults.misplaced += 1;
      if (!same(value, item.value)) faults.wrong += 1;
    }
    for (const name of this.alive.keys()) if (!seen.has(name)) faults.lost += 1;
    return faults;
  }

  /** After a reset: the head's ids are new, minted in key order, its keys and values unchanged. */
  reseat(before: readonly ItemId[], field: Field): void {
    List.render([field.head()]).forEach((item, at) => {
      const old = before[at];
      if (old === undefined) return;
      const entry = this.alive.get(old.name);
      if (entry === undefined) return;
      this.alive.delete(old.name);
      this.alive.set(item.id.name, entry);
    });
  }
}

/** The keys a write changed on the items it read, by their bytes against the view. */
const intended = (view: Chunk, written: readonly Written[]): Intent[] => {
  const held = new Map(List.render([view]).map((item) => [item.id.name, item.value] as const));
  const out: Intent[] = [];
  for (const each of written) {
    const now = objectOf(each.value);
    if (each.id === undefined || now === undefined) continue;
    const was = objectOf(held.get(each.id.name) ?? null);
    if (was === undefined) continue;
    for (const key of ["a", "b"] as const) {
      const [a, b] = [now[key], was[key]];
      if (a !== undefined && b !== undefined && !same(a, b)) out.push([each.id, key, a]);
    }
  }
  return out;
};

/** Each op's item's key in `view`: a drop's, a move's or a set's. */
const seenIn = (view: Chunk, ops: readonly Op[]): (Span | undefined)[] => {
  const keyed = List.keyed([view]);
  return ops.map((op) => {
    if (op.kind !== "drop" && op.kind !== "move" && op.kind !== "set") return undefined;
    return keyed.find(([, item]) => item.id.name === op.id.name)?.[0];
  });
};

/** A record's op applied to a device's view in `router`'s keys, its keys translated through the
 * maps made before `upto`, its writer `own` once it has an index. */
const apply = (
  view: Chunk,
  router: Router,
  maps: KeyMaps,
  upto: number,
  own: number | undefined,
  op: Op,
): void => {
  const named = (span: Span): Span =>
    own === undefined ? span : { run: Runs.resolve(span.run, [own]), off: span.off, len: span.len };
  const idOf = (id: ItemId): ItemId => (own === undefined ? id : id.resolved([own]));
  const read = new Set<Inc>();
  const find = (id: ItemId): Span | undefined =>
    List.keyed([view]).find(([, item]) => item.id.name === id.name)?.[0];
  switch (op.kind) {
    case "put": {
      let next = 0;
      for (const span of op.spans)
        for (const piece of maps.current(named(span), upto, read)) {
          const placed: Item[] = op.items
            .slice(next, next + piece.len)
            .map((item) => ({ id: idOf(item.id), value: item.value }));
          next += placed.length;
          view.put(router, new Seg(piece.run, piece.off, piece.len, ""), placed);
        }
      return;
    }
    case "drop": {
      const key = find(idOf(op.id));
      if (key !== undefined) view.take(router, key);
      return;
    }
    case "move": {
      const key = find(idOf(op.id));
      const [span] = op.spans;
      if (key === undefined || span === undefined) return;
      const to = maps.current(named(span), upto, read);
      const only = to[0];
      if (to.length !== 1 || only === undefined)
        throw new EmbeddedInvariantError("a move's key, translated, is not one key");
      if (view.text.held(router, only).pieces.length > 0) return;
      const item = view.take(router, key);
      if (item !== undefined) view.put(router, new Seg(only.run, only.off, 1, ""), [item]);
      return;
    }
    case "set": {
      const key = find(idOf(op.id));
      if (key === undefined) return;
      const item = view.item(router, key);
      if (item !== undefined && objectOf(item.value) !== undefined)
        item.value = Fold.assign(item.value, op.key, op.value);
      return;
    }
    default:
      throw new EmbeddedInvariantError("a text op in a list");
  }
};

class World {
  readonly field: Field;
  readonly writers = new Writers();
  rows: Rec[] = [];
  readonly folded = new Set<number>();
  readonly oracle = new Oracle();
  readonly atFolds = faultless();
  nextRec = 0;
  nextIdentity: number;
  /** The control's ids. */
  readonly fresh: Counter = { next: 0 };
  applied = 0;
  resets = 0;
  refusedAtReset = 0;
  stale = 0;
  /** Puts, drops, moves and sets folded. */
  readonly kinds = [0, 0, 0, 0];
  writes = 0;
  movedWrites = 0;
  movesAuthored = 0;
  /** Every folded row's bytes, FNV-1a, each read back to the same bytes. */
  rowsHash = 0x811c9dc5;

  constructor(
    seed: number,
    per: number,
    readonly pad: number,
    bound: Bound,
    readonly random: Random,
    readonly refuse: number,
    routing: Routing,
    /** How written items match the view's: a list of plain values when by value. */
    readonly identity: Identity,
  ) {
    const values = Array.from({ length: seed }, (_, at) =>
      identity === "id" ? valued(at, pad) : (PLAIN[at % PLAIN.length] ?? 0),
    );
    this.field = new Field(values, per, bound, routing);
    this.writers.admit(seeder());
    this.oracle.seed(this.field);
    this.nextIdentity = seed;
  }

  fold(): void {
    const rows = this.rows;
    this.rows = [];
    const owns = rows.map((rec) => this.writers.admit(rec.writer));
    rows.forEach((rec, at) => {
      const own = owns[at] ?? 0;
      const bytes = new Row(rec.ops).encode(Row.OWN);
      if (!sameBytes(new Row(Row.decode(bytes, Row.OWN).ops).encode(Row.OWN), bytes))
        throw new EmbeddedInvariantError("a row read back apart");
      this.rowsHash = fnv(this.rowsHash, bytes);
      for (const op of rec.ops) {
        this.oracle.apply(op, own);
        const kind = op.kind === "put" ? 0 : op.kind === "drop" ? 1 : op.kind === "move" ? 2 : 3;
        this.kinds[kind] = (this.kinds[kind] ?? 0) + 1;
      }
      this.oracle.intend(rec.intent, own);
    });
    this.field.fold(
      rows.map((rec, at) => [owns[at] ?? 0, rec] as const),
      this.fresh,
    );
    for (const rec of rows) {
      this.folded.add(rec.id);
      this.applied += 1;
    }
    const faults = this.oracle.check(this.field);
    this.atFolds.dup += faults.dup;
    this.atFolds.lost += faults.lost;
    this.atFolds.extra += faults.extra;
    this.atFolds.misplaced += faults.misplaced;
    this.atFolds.wrong += faults.wrong;
  }

  /** docs/spec/sync/reset.md, Ids: the rows logged fold, every id is minted again, and each
   * device's unsent write is replayed against the reset head, refused when it names an id read
   * before. A stale row dropping an id read before the reset is then folded, and must be no work. */
  reset(devices: readonly Dev[]): void {
    this.fold();
    const ids = List.render([this.field.head()]).map((item) => item.id);
    const old = ids[0];
    this.field.reset();
    this.oracle.reseat(ids, this.field);
    this.resets += 1;
    for (const d of devices) {
      d.sync(this);
      const pending = d.pending;
      d.pending = [];
      for (const rec of pending) {
        const view = d.view(this);
        let ops: Op[];
        try {
          ops = List.diff([view], rec.written, this.identity, d.author, d.counter, d.router);
        } catch {
          this.refusedAtReset += 1;
          continue;
        }
        if (ops.length > 0) d.pending.push({ ...rec, ops, seen: seenIn(view, ops) });
      }
    }
    if (old !== undefined) {
      this.rows.push({
        id: this.nextRec++,
        writer: seeder(),
        ops: [{ kind: "drop", id: old, spans: [] }],
        seen: [undefined],
        written: [],
        intent: [],
        sent: true,
      });
      this.stale += 1;
      this.fold();
    }
  }
}

class Dev {
  readonly writer: Writer;
  index: number | undefined;
  readonly counter: Counter = { next: 1 };
  head: Chunk;
  router: Router;
  since: number;
  pending: Rec[] = [];
  offline = false;

  constructor(index: number, world: World) {
    this.writer = writer(index);
    this.head = world.field.head();
    this.router = world.field.router.clone();
    this.since = world.field.version;
  }

  get author(): Author {
    return Author.device(this.index ?? OWN);
  }

  view(world: World): Chunk {
    const view = this.head.clone();
    for (const rec of this.pending)
      for (const op of rec.ops)
        apply(view, this.router, world.field.maps, this.since, this.index, op);
    return view;
  }

  /** One whole-array write: `edits` changes to its view's items (a move, a drop, a put or, with
   * odds `sets`, one key of an item set), diffed against the view. With `hot`, half the moves and
   * sets take the view's first item. */
  write(world: World, edits: number, hot: boolean, sets: number): void {
    const view = this.view(world);
    const written: Written[] = List.render([view]).map((item) => ({
      id: item.id,
      value: item.value,
    }));
    let moved = false;
    for (let edit = 0; edit < edits; edit++) {
      const n = written.length;
      const set = world.random.next() < sets && world.identity === "id";
      const roll = world.random.next();
      if (set && n > 0) {
        const at = hot && world.random.next() < 0.5 ? 0 : world.random.below(n);
        const key = world.random.next() < 0.5 ? "a" : "b";
        const value = PALETTE[world.random.below(PALETTE.length)] ?? 0;
        const each = written[at];
        const object = each === undefined ? undefined : objectOf(each.value);
        if (each !== undefined && object !== undefined)
          written[at] = { id: each.id, value: { ...object, [key]: value } };
      } else if (roll < 0.45 && n > 0) {
        const from = hot && world.random.next() < 0.5 ? 0 : world.random.below(n);
        const to = world.random.below(n);
        const [item] = written.splice(from, 1);
        if (item !== undefined) written.splice(Math.min(to, written.length), 0, item);
        moved ||= from !== to;
      } else if (roll < 0.6 && n > 0) written.splice(world.random.below(n), 1);
      else {
        const at = world.random.below(n + 1);
        const id = world.nextIdentity++;
        const value =
          world.identity === "id"
            ? valued(id, world.pad)
            : (PLAIN[world.random.below(PLAIN.length)] ?? 0);
        written.splice(at, 0, { id: undefined, value });
      }
    }
    const intent = intended(view, written);
    const ops = List.diff([view], written, world.identity, this.author, this.counter, this.router);
    world.writes += 1;
    if (edits === 1 && moved) {
      world.movedWrites += 1;
      world.movesAuthored += ops.filter((op) => op.kind === "move").length;
    }
    if (ops.length === 0 && intent.length === 0) return;
    this.pending.push({
      id: world.nextRec++,
      writer: this.writer,
      ops,
      seen: seenIn(view, ops),
      written,
      intent,
      sent: false,
    });
  }

  send(world: World, max: number): void {
    let n = 0;
    let index = 0;
    while (index < this.pending.length) {
      const rec = this.pending[index];
      if (rec === undefined) break;
      if (rec.sent) {
        index += 1;
        continue;
      }
      if (n >= max) break;
      n += 1;
      if (world.random.next() < world.refuse) {
        this.pending.splice(index, 1);
        continue;
      }
      rec.sent = true;
      world.rows.push({ ...rec });
      index += 1;
    }
  }

  sync(world: World): void {
    this.head = world.field.head();
    this.router = world.field.router.clone();
    this.since = world.field.version;
    this.index ??= world.writers.get(this.writer);
    this.pending = this.pending.filter((rec) => !world.folded.has(rec.id));
  }
}

interface Config {
  readonly name: string;
  readonly devices: number;
  readonly steps: number;
  readonly runs: number;
  readonly bytes: number;
  readonly refuse: number;
  readonly seed: number;
  readonly hot: boolean;
  readonly reset: number;
  readonly multi: number;
  readonly sets: number;
  readonly identity: Identity;
}

export const NONE = Number.MAX_SAFE_INTEGER;

const config = (
  name: string,
  [devices, steps, runs, bytes]: readonly [number, number, number, number],
  refuse: number,
  seed: number,
  hot: boolean,
  [reset, multi, sets]: readonly [number, number, number],
  identity: Identity,
): Config => ({
  name,
  devices,
  steps,
  runs,
  bytes,
  refuse,
  seed,
  hot,
  reset,
  multi,
  sets,
  identity,
});

const CONFIGS: readonly Config[] = [
  config("single edits: 3 devices, 200 steps", [3, 200, 3, 96], 0.0, 6, false, [0, 0, 0.15], "id"),
  config("refusals: 4 devices, 240 steps", [4, 240, 3, 96], 0.15, 6, false, [0, 0, 0.15], "id"),
  config("hot item: 6 devices, 300 steps", [6, 300, 3, 128], 0.05, 8, true, [0, 0, 0.15], "id"),
  config(
    "multi-edit writes: 4 devices, 300 steps",
    [4, 300, 3, 96],
    0.1,
    8,
    false,
    [0, 0.3, 0.15],
    "id",
  ),
  config(
    "size bound only: 4 devices, 400 steps, bytes 64",
    [4, 400, NONE, 64],
    0.1,
    4,
    false,
    [0, 0.15, 0.15],
    "id",
  ),
  config(
    "run bound only: 4 devices, 400 steps, runs 2",
    [4, 400, 2, NONE],
    0.1,
    4,
    false,
    [0, 0.15, 0.15],
    "id",
  ),
  config(
    "deep: 5 devices, 600 steps, runs 2 and bytes 80",
    [5, 600, 2, 80],
    0.1,
    4,
    true,
    [0, 0.15, 0.15],
    "id",
  ),
  config("resets: 4 devices, 400 steps", [4, 400, 3, 96], 0.1, 6, false, [0.01, 0.15, 0.15], "id"),
  config(
    "keys: 2 devices set the keys of one item, 300 steps",
    [2, 300, 3, 96],
    0.0,
    4,
    true,
    [0, 0.3, 0.8],
    "id",
  ),
  config(
    "plain values: 4 devices, 300 steps, duplicates and floats",
    [4, 300, 3, 96],
    0.1,
    8,
    true,
    [0, 0.3, 0],
    "value",
  ),
];

const fuzz = (
  seed: number,
  o: Config,
  routing: Routing,
): { world: World; converged: boolean; faults: Faults } => {
  const world = new World(
    o.seed,
    NONE,
    0,
    { bytes: o.bytes, chars: NONE, runs: o.runs },
    new Random(seed),
    o.refuse,
    routing,
    o.identity,
  );
  const devices = Array.from({ length: o.devices }, (_, index) => new Dev(index + 1, world));
  for (let step = 0; step < o.steps; step++) {
    if (world.random.next() < o.reset) {
      world.reset(devices);
      continue;
    }
    const d = devices[world.random.below(devices.length)];
    if (d === undefined) continue;
    const roll = world.random.next();
    if (roll < 0.55) {
      const edits = world.random.next() < o.multi ? 2 + world.random.below(2) : 1;
      d.write(world, edits, o.hot, o.sets);
    } else if (roll < 0.7) {
      if (!d.offline) d.send(world, 1 + world.random.below(4));
    } else if (roll < 0.82) world.fold();
    else if (roll < 0.95) {
      if (!d.offline) d.sync(world);
    } else d.offline = !d.offline;
  }
  for (const d of devices) d.offline = false;
  for (let round = 0; round < 1000; round++) {
    if (devices.every((d) => d.pending.length === 0)) break;
    for (const d of devices) d.send(world, NONE);
    world.fold();
    for (const d of devices) d.sync(world);
  }
  world.fold();
  world.field.reread();
  const head = world.field.head().encode();
  let converged = true;
  for (const d of devices) {
    d.sync(world);
    const view = d.view(world).encode();
    converged &&=
      d.pending.length === 0 &&
      view.length === head.length &&
      view.every((byte, index) => byte === head[index]);
  }
  const end = world.oracle.check(world.field);
  const faults: Faults = {
    dup: end.dup + world.atFolds.dup,
    lost: end.lost + world.atFolds.lost,
    extra: end.extra + world.atFolds.extra,
    misplaced: end.misplaced + world.atFolds.misplaced,
    wrong: end.wrong + world.atFolds.wrong,
  };
  return { world, converged, faults };
};

export const hex = (hash: number): string => hash.toString(16).padStart(8, "0");

const search = (o: Config, seeds: number, routing: Routing): Record<string, unknown> => {
  let [failures, threw] = [0, 0];
  let first: string | null = null;
  const kinds = { converged: 0, dup: 0, lost: 0, extra: 0, misplaced: 0, wrong: 0 };
  let [rekeys, splits, applied, absent, resets, refused, stale, writes] = [0, 0, 0, 0, 0, 0, 0, 0];
  let [moved, authored, chunkBytes, indexBytes] = [0, 0, 0, 0];
  const ops = [0, 0, 0, 0];
  const hash = { value: 0x811c9dc5 };
  let rowsHash = 0x811c9dc5;
  for (let seed = 1; seed <= seeds; seed++) {
    let ran: ReturnType<typeof fuzz>;
    try {
      ran = fuzz(seed, o, routing);
    } catch (error) {
      threw += 1;
      failures += 1;
      first ??= `seed ${seed}: ${errorMessage(error)}`;
      continue;
    }
    const world = ran.world;
    rekeys += world.field.rekeys;
    splits += world.field.splits;
    applied += world.applied;
    absent += world.oracle.absent;
    resets += world.resets;
    refused += world.refusedAtReset;
    stale += world.stale;
    writes += world.writes;
    moved += world.movedWrites;
    authored += world.movesAuthored;
    world.kinds.forEach((n, at) => (ops[at] = (ops[at] ?? 0) + n));
    const word = new Uint8Array(4);
    new DataView(word.buffer).setUint32(0, world.rowsHash, true);
    rowsHash = fnv(rowsHash, word);
    const [c, i] = world.field.digest(hash);
    chunkBytes += c;
    indexBytes += i;
    const f = ran.faults;
    const flags = [
      !ran.converged,
      f.dup > 0,
      f.lost > 0,
      f.extra > 0,
      f.misplaced > 0,
      f.wrong > 0,
    ];
    if (flags.some((flag) => flag) || bad(f)) {
      failures += 1;
      first ??= `seed ${seed}`;
      kinds.converged += flags[0] ? 1 : 0;
      kinds.dup += flags[1] ? 1 : 0;
      kinds.lost += flags[2] ? 1 : 0;
      kinds.extra += flags[3] ? 1 : 0;
      kinds.misplaced += flags[4] ? 1 : 0;
      kinds.wrong += flags[5] ? 1 : 0;
    }
  }
  return {
    lists: o.name,
    control: routing,
    seeds,
    failures,
    kinds,
    threw,
    first,
    writes,
    appliedRecords: applied,
    ops: { put: ops[0], drop: ops[1], move: ops[2], set: ops[3] },
    opsOnAbsentItems: absent,
    movesAMoveWrite: ratio(authored, moved),
    rekeys,
    indexSplits: splits,
    resets,
    refusedAtReset: refused,
    staleRowsAfterReset: stale,
    finalChunkBytes: chunkBytes,
    finalIndexBytes: indexBytes,
    digest: hex(hash.value),
    rowDigest: hex(rowsHash),
  };
};

export class Lists {
  /** Prints a line a config; false when the search failed or its control found nothing. */
  static run(this: void, seeds: number, flag: string | undefined): boolean {
    const routing: Routing | undefined =
      flag === undefined ? "none" : flag === "key" ? "key" : undefined;
    if (routing === undefined) return false;
    let failed = 0;
    for (const o of CONFIGS) {
      const line = search(o, seeds, routing);
      failed += Number(line.failures);
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
    return routing === "none" ? failed === 0 : failed > 0;
  }
}
