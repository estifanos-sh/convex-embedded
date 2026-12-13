/**
 * The TypeScript half of the chunk core's parity (`bench/merge/src/merge/chunk.rs` is the Rust
 * half, `bench/merge/src/merge/chunk/world.rs` the same harness): `search <seeds>` runs
 * k4fix.md's adversarial search over every config and prints one line each, with a digest of every
 * seed's final chunks and router; `marks <seeds>` the same with
 * wmarkspike.md's mark ops and mark oracle; `ahead` a session's return by hand (`chunkahead.ts`); `hostile` one row naming 1,000,000 offsets over 10
 * chars; `codec` prints seeded chunks, rows and answers in hex; `lists <seeds>` the lists
 * search (`chunklists.ts`); `trees <seeds>` the trees search (`chunktrees.ts`); `keyed <seeds>`
 * the keyed values' search and `keyedhostile` their bounds (`chunkkeyed.ts`);
 * `kinds <seeds>` every kind through a field's render and diff, nested containers among them
 * (`chunkkinds.ts`); `oracle <fixture> [plain]` the keyed register's Lean fixtures
 * (`chunkoracle.ts`). Every line must match the Rust core's.
 */
import type { Value } from "convex/values";

import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import { Writer } from "../../src/sequence/writer";
import { Chunk } from "../../src/sequence/chunk/codec";
import { type Bound, type Chunks, type Content, Fold } from "../../src/sequence/chunk/fold";
import {
  type Inc,
  Key,
  OWN,
  type Run,
  incElement,
  resolveRun,
  runLevels,
  sameRun,
} from "../../src/sequence/chunk/key";
import { Author } from "../../src/sequence/chunk/author";
import { KeyMaps } from "../../src/sequence/chunk/keymaps";
import { Marks, type Stretch } from "../../src/sequence/chunk/marks";
import { type Counter, mintRun } from "../../src/sequence/chunk/mint";
import { type Op, Row } from "../../src/sequence/chunk/op";
import { Answer } from "../../src/sequence/chunk/answer";
import { type Entry, Router } from "../../src/sequence/chunk/router";
import { Writers } from "../../src/sequence/chunk/writers";
import { Tie } from "../../src/sequence/chunk/tie";
import { type Span, Text } from "../../src/sequence/chunk/text";
import { countScalars, scalarUnit } from "../../src/sequence/chunk/scalars";
import { Seg, textSeg } from "../../src/sequence/chunk/seg";
import { Valued } from "../../src/sequence/chunk/valued";
import { Values } from "../../src/sequence/chunk/values";
import { Aheads } from "./chunkahead";
import { Keyed } from "./chunkkeyed";
import { Kinds } from "./chunkkinds";
import { Mirror } from "./chunkmirror";
import { Lists } from "./chunklists";
import { Oracle } from "./chunkoracle";
import { Trees } from "./chunktrees";

/** k4fix's seeded generator, the same in both ports. */
export class Random {
  constructor(private state: number) {}

  next(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  below(n: number): number {
    return Math.floor(this.next() * n);
  }
}

const idChar = (id: number): string => {
  const code = id + 0x100;
  return String.fromCodePoint(code >= 0xd800 ? code + 0x800 : code);
};

const charId = (c: string): number => {
  const code = c.codePointAt(0) ?? 0;
  return (code >= 0xe000 ? code - 0x800 : code) - 0x100;
};

export const writer = (index: number): Writer => Writer.replica(`chunk writer ${index}`);

/** The tie of the writer a check mints under where it names no device of its own. */
export const TIE = new Tie(0x5eed7e1e, 1);

const runKey = (run: Run): string =>
  run
    .map((element) =>
      element.kind === "at"
        ? `a${element.position}w${typeof element.author.who === "number" ? element.author.who : `n${element.author.who.named}`}${element.author.minter}`
        : element.kind === "off"
          ? `o${element.off}`
          : `${element.kind}${element.inc}`,
    )
    .join(",");

/** A mark as its author saw it: the identities of the chars it named. */
interface Marked {
  readonly key: string;
  readonly value: Value | undefined;
  readonly ids: readonly number[];
}

interface Rec {
  readonly id: number;
  readonly writer: Writer;
  ops: Op[];
  readonly ins: number[];
  readonly del: number[];
  readonly mark: Marked | undefined;
  sent: boolean;
}

class Store implements Chunks {
  readonly chunks = new Map<Inc, Chunk>();
  readonly valued = new Map<Inc, Values>();
  reads = 0;

  read(inc: Inc): Chunk {
    this.reads += 1;
    const chunk = this.chunks.get(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`chunk ${inc}`);
    return chunk.clone();
  }

  values(number: Inc): Values {
    this.reads += 1;
    const values = this.valued.get(number);
    if (values === undefined) throw new EmbeddedInvariantError(`value chunk ${number}`);
    return Values.decode(values.encode(), number);
  }
}

class Container {
  router: Router;
  valued: Valued;
  readonly store = new Store();
  readonly maps = new KeyMaps();
  readonly next = { inc: 1 };
  readonly content: Content = "marks";
  version = 1;
  rekeys = 0;
  byLevels = 0;
  translated = 0;
  walked = 0;

  constructor(
    seed: string,
    readonly bound: Bound,
  ) {
    const segs = seed.length === 0 ? [] : [textSeg([incElement(1)], 0, seed)];
    const chunk = new Chunk(1, new Text(segs));
    this.store.chunks.set(1, chunk);
    const fold = new Fold(
      "text",
      new Router([{ inc: 1, version: 0, chars: chunk.text.chars }]),
      this.maps,
      this.store,
    );
    fold.chunk(1);
    const born = fold.finish(this.bound, this.next, 0);
    for (const map of born.maps) this.store.chunks.delete(map.inc);
    for (const each of born.chunks) this.store.chunks.set(each.inc, each);
    this.store.reads = 0;
    this.router = born.router;
    this.next.inc += 1;
    this.valued = Valued.empty(this.next.inc);
    this.store.valued.set(this.next.inc, new Values(this.next.inc));
  }

  /** One fold, giving each record's writer an index in the field's dictionary `writers` at its
   * first record. */
  fold(records: readonly (readonly [Writer, readonly Op[]])[], writers: Writers): void {
    const owns = records.map(([writer]) => writers.admit(writer));
    const fold = new Fold(
      this.content,
      this.router.clone(),
      this.maps,
      this.store,
      undefined,
      undefined,
      undefined,
      this.valued.clone(),
    );
    records.forEach(([, ops], index) => {
      const own = owns[index] ?? 0;
      for (const op of ops) {
        fold.step(op, [own]);
      }
    });
    const folded = fold.finish(this.bound, this.next, this.version);
    const entered = new Map(folded.values.map((values) => [values.number, values]));
    const applied = folded.valued.apply(
      folded.counts,
      (number) => {
        const values = entered.get(number);
        if (values === undefined) return this.store.values(number);
        entered.delete(number);
        return values;
      },
      this.bound,
      this.next,
      this.version,
    );
    for (const number of applied.dropped) this.store.valued.delete(number);
    for (const values of [...entered.values(), ...applied.written])
      this.store.valued.set(values.number, values);
    this.valued = folded.valued;
    this.walked += folded.walked;
    this.translated += folded.translated;
    this.rekeys += folded.maps.length;
    this.byLevels += folded.byLevels;
    for (const chunk of folded.chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const map of folded.maps) {
      this.store.chunks.delete(map.inc);
      this.maps.insert(map);
    }
    this.router = folded.router;
    this.version += 1;
  }

  /** Every chunk in router order, as one text and its marks, each mark naming its value as
   * {@link named} does: the id a device's view names it by. */
  head(): Chunk {
    const segs: Seg[] = [];
    const stretches: Stretch[] = [];
    let base = 0;
    for (const entry of this.router.entries) {
      const chunk = this.store.chunks.get(entry.inc);
      if (chunk === undefined) continue;
      for (const seg of chunk.text.segs) segs.push(new Seg(seg.run, seg.off, seg.len, seg.text));
      for (const stretch of chunk.marks.stretches)
        stretches.push({ ...stretch, start: stretch.start + base, id: this.#named(stretch.id) });
      base += chunk.text.chars;
    }
    return new Chunk(0, new Text(segs), new Marks(stretches));
  }

  /** The id {@link named} gives the value the field's value chunks hold for `id`. */
  #named(id: number): number {
    const number = this.valued.find(id);
    const value = number === undefined ? undefined : this.store.valued.get(number)?.get(id);
    if (value === undefined)
      throw new EmbeddedInvariantError(`a mark's id ${id} no value chunk holds`);
    return named(value) ?? 0;
  }

  digest(hash: { value: number }): number {
    const out = new Bytes();
    this.router.write(out);
    const parts: Uint8Array[] = [out.finish()];
    let bytes = 0;
    for (const entry of this.router.entries) {
      const chunk = this.store.chunks.get(entry.inc);
      if (chunk === undefined) continue;
      const encoded = chunk.encode();
      bytes += encoded.length;
      parts.push(encoded);
    }
    for (const shelf of this.valued.shelves) {
      const values = this.store.valued.get(shelf.number);
      if (values !== undefined) parts.push(values.encode());
    }
    for (const part of parts)
      for (const byte of part) hash.value = Math.imul(hash.value ^ byte, 0x01000193) >>> 0;
    return bytes;
  }
}

/** A mark op's key, value and spans. */
type Mark = readonly [string, Value | undefined, readonly Span[]];

/** A record's ops in the keys of the incarnations that stand at `upto`: its deletes, its insert's
 * pieces, then its marks. */
class Translated {
  constructor(
    readonly dels: readonly Span[],
    readonly ins: readonly Seg[],
    readonly marks: readonly Mark[],
  ) {}

  /** Applies them to a view whose keys are `router`'s. */
  apply(view: Chunk, router: Router): void {
    for (const span of this.dels) view.strike(router, span);
    for (const seg of this.ins) view.place(router, new Seg(seg.run, seg.off, seg.len, seg.text));
    for (const [key, value, spans] of this.marks)
      for (const span of spans) view.paint(router, span, key, named(value));
  }
}

const translate = (
  maps: KeyMaps,
  ops: readonly Op[],
  upto: number,
  own: number | undefined,
): Translated => {
  const read = new Set<Inc>();
  const held = (span: Span): Span =>
    own === undefined ? span : { run: resolveRun(span.run, [own]), off: span.off, len: span.len };
  const dels: Span[] = [];
  const ins: Seg[] = [];
  const marks: Mark[] = [];
  for (const op of ops) {
    if (op.kind === "delete")
      for (const span of op.spans) dels.push(...maps.current(held(span), upto, read));
    else if (op.kind === "insert") {
      let rest = op.text;
      for (const span of op.spans)
        for (const piece of maps.current(held(span), upto, read)) {
          const cut = scalarUnit(rest, piece.len);
          ins.push(textSeg(piece.run, piece.off, rest.slice(0, cut)));
          rest = rest.slice(cut);
        }
    } else if (op.kind === "mark") {
      const spans: Span[] = [];
      for (const span of op.spans) spans.push(...maps.current(held(span), upto, read));
      marks.push([op.key, op.value, spans]);
    }
  }
  return new Translated(dels, ins, marks);
};

/** What the mark oracle found, by (char, mark key) (wmarkspike.md, The search). */
interface Faults {
  lost: number;
  resurrected: number;
  wrong: number;
  extra: number;
  marked: number;
}

const faultless = (): Faults => ({ lost: 0, resurrected: 0, wrong: 0, extra: 0, marked: 0 });

const faulty = (faults: Faults): boolean =>
  faults.lost + faults.resurrected + faults.wrong + faults.extra > 0;

const spelled = (value: Value): string => {
  const out = new Bytes();
  out.value(value);
  return Hex.encode(out.finish());
};

/** The id a device's view names a mark's value by, and {@link Container.head} the deployment's: its
 * spelling's FNV-1a hash, so equal values share one whichever ids the field's value chunks gave
 * them. */
const named = (value: Value | undefined): number | undefined => {
  if (value === undefined) return undefined;
  let hash = 0x811c9dc5;
  for (const char of spelled(value)) hash = Math.imul(hash ^ char.charCodeAt(0), 0x01000193) >>> 0;
  return hash;
};

/** A mark section's canonical bytes over a whole view: equal marks on equal chars, whatever their
 * keys. */
const section = (view: Chunk): string => {
  const out = new Bytes();
  view.marks.write(out, view.text.chars);
  return Hex.encode(out.finish());
};

class World {
  readonly field: Container;
  quiet = false;
  readonly atFolds: Faults = faultless();
  readonly writers = new Writers();
  rows: Rec[] = [];
  readonly folded = new Set<number>();
  readonly applied: Rec[] = [];
  readonly snapshots: string[] = [];
  readonly seedIds: number[] = [];
  nextId = 0;
  nextRec = 0;
  sentDeepest = 0;

  constructor(
    seedLen: number,
    bound: Bound,
    readonly random: Random,
    readonly refuse: number,
  ) {
    let seed = "";
    for (let at = 0; at < seedLen; at++) {
      this.seedIds.push(this.nextId);
      seed += idChar(this.nextId);
      this.nextId += 1;
    }
    this.field = new Container(seed, bound);
  }

  fold(): void {
    const rows = this.rows;
    this.rows = [];
    this.field.fold(
      rows.map((rec) => [rec.writer, rec.ops] as const),
      this.writers,
    );
    for (const rec of rows) {
      this.folded.add(rec.id);
      this.applied.push(rec);
    }
    if (this.quiet) return;
    const head = this.field.head();
    this.snapshots.push(head.text.render());
    if (rows.some((rec) => rec.mark !== undefined)) {
      const faults = marksAgainst(this, head);
      this.atFolds.lost += faults.lost;
      this.atFolds.resurrected += faults.resurrected;
      this.atFolds.wrong += faults.wrong;
      this.atFolds.extra += faults.extra;
    }
  }
}

/** The mark oracle: each surviving char's value under each mark key is the last committed op whose
 * author saw that char, none when it cleared it. */
const marksAgainst = (world: World, head: Chunk): Faults => {
  const oracle = new Map<string, string>();
  const ever = new Set<string>();
  for (const rec of world.applied) {
    const mark = rec.mark;
    if (mark === undefined) continue;
    for (const id of mark.ids) {
      const name = `${id}|${mark.key}`;
      ever.add(name);
      if (mark.value === undefined) oracle.delete(name);
      else oracle.set(name, String(named(mark.value)));
    }
  }
  const ids = Array.from(head.text.render(), charId);
  const store = new Map<string, string>();
  for (const stretch of head.marks.stretches) {
    const value = String(stretch.id);
    for (let at = stretch.start; at < stretch.start + stretch.len; at++) {
      const id = ids[at];
      if (id === undefined) throw new EmbeddedInvariantError("a stretch past the head's chars");
      const name = `${id}|${stretch.key}`;
      if (store.has(name))
        throw new EmbeddedInvariantError("two stretches of one mark key overlap");
      store.set(name, value);
    }
  }
  const alive = new Set(ids);
  const faults = faultless();
  for (const [name, want] of oracle) {
    if (!alive.has(Number(name.slice(0, name.indexOf("|"))))) continue;
    faults.marked += 1;
    const got = store.get(name);
    if (got === undefined) faults.lost += 1;
    else if (got !== want) faults.wrong += 1;
  }
  for (const name of store.keys()) {
    if (oracle.has(name)) continue;
    if (ever.has(name)) faults.resurrected += 1;
    else faults.extra += 1;
  }
  return faults;
};

const joined = (spans: Span[], char: Span): void => {
  const last = spans[spans.length - 1];
  if (last !== undefined && sameRun(last.run, char.run) && last.off + last.len === char.off)
    spans[spans.length - 1] = { run: last.run, off: last.off, len: last.len + 1 };
  else spans.push({ run: char.run, off: char.off, len: 1 });
};

const keyOf = (span: Span | undefined): Key | undefined =>
  span === undefined ? undefined : Key.char(span.run, span.off);

class Dev {
  readonly writer: Writer;
  /** Its index in the field's dictionary, once a check read it. */
  index: number | undefined;
  readonly chars: Counter = { next: 1 };
  head: Chunk;
  router: Router;
  since: number;
  pending: Rec[] = [];
  #seen: [Chunk, number] | undefined;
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
    let [view, count] = this.#seen ?? [this.head.clone(), 0];
    for (; count < this.pending.length; count++) {
      const rec = this.pending[count];
      if (rec === undefined) continue;
      translate(world.field.maps, rec.ops, this.since, this.index).apply(view, this.router);
    }
    this.#seen = [view, count];
    return view;
  }

  #snap(world: World): void {
    if (!world.quiet) world.snapshots.push(this.view(world).text.render());
  }

  len(world: World): number {
    return this.view(world).text.chars;
  }

  kind(world: World, pos: number, len: number): void {
    const view = this.view(world).text;
    const p = Math.min(pos, view.chars);
    const left = p > 0 ? view.at(p - 1) : undefined;
    const right = view.at(p);
    const ids: number[] = [];
    let text = "";
    for (let at = 0; at < len; at++) {
      ids.push(world.nextId);
      text += idChar(world.nextId);
      world.nextId += 1;
    }
    const made = mintRun(
      keyOf(left),
      keyOf(right),
      len,
      this.author,
      this.writer.tie,
      this.chars,
      this.router,
    );
    this.pending.push({
      id: world.nextRec++,
      writer: this.writer,
      ops: [{ kind: "insert", spans: [{ run: made.run, off: made.off, len }], text }],
      ins: ids,
      del: [],
      mark: undefined,
      sent: false,
    });
    this.#snap(world);
  }

  /** The chars at visible positions `pos` to `pos + len` of its view, as spans, and their
   * identities. */
  #named(world: World, pos: number, len: number): [Span[], number[]] {
    const view = this.view(world).text;
    const take = Math.min(len, Math.max(view.chars - pos, 0));
    const rendered = Array.from(view.render());
    const spans: Span[] = [];
    const ids: number[] = [];
    for (let at = pos; at < pos + take; at++) {
      const char = view.at(at);
      if (char === undefined) continue;
      const c = rendered[at];
      if (c !== undefined) ids.push(charId(c));
      joined(spans, char);
    }
    return [spans, ids];
  }

  erase(world: World, pos: number, len: number): void {
    if (pos >= this.len(world)) return;
    const [spans, ids] = this.#named(world, pos, len);
    this.pending.push({
      id: world.nextRec++,
      writer: this.writer,
      ops: [{ kind: "delete", spans }],
      ins: [],
      del: ids,
      mark: undefined,
      sent: false,
    });
    this.#snap(world);
  }

  /** Marks the chars at visible positions `pos` to `pos + len` of its view: the op names their
   * keys as a delete range does. */
  mark(world: World, pos: number, len: number, key: string, value: Value | undefined): void {
    if (pos >= this.len(world)) return;
    const [spans, ids] = this.#named(world, pos, len);
    this.pending.push({
      id: world.nextRec++,
      writer: this.writer,
      ops: [{ kind: "mark", key, value, spans }],
      ins: [],
      del: [],
      mark: { key, value, ids },
      sent: false,
    });
    this.#snap(world);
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
        this.#seen = undefined;
        continue;
      }
      rec.sent = true;
      for (const op of rec.ops)
        for (const span of op.spans)
          world.sentDeepest = Math.max(world.sentDeepest, runLevels(span.run));
      world.rows.push({ ...rec, ops: [...rec.ops] });
      index += 1;
    }
    this.#snap(world);
  }

  sync(world: World): void {
    this.head = world.field.head();
    this.router = world.field.router.clone();
    this.since = world.field.version;
    this.index ??= world.writers.get(this.writer);
    this.pending = this.pending.filter((rec) => !world.folded.has(rec.id));
    this.#seen = undefined;
    this.#remint(world);
    this.#snap(world);
  }

  /** Fix 3: every unsent record is minted again in the head's keys; a record in flight keeps the
   * keys it was sent in. */
  #remint(world: World): void {
    const maps = world.field.maps;
    const esc = this.head.clone();
    const fresh = this.head.clone();
    const now = new Map<string, Span>();
    const through = (spans: readonly Span[]): Span[] => {
      const out: Span[] = [];
      for (const span of spans)
        for (let k = 0; k < span.len; k++) {
          const off = span.off + k;
          joined(out, now.get(`${runKey(span.run)}|${off}`) ?? { run: span.run, off, len: 1 });
        }
      return out;
    };
    for (const rec of this.pending) {
      const translated = translate(maps, rec.ops, this.since, this.index);
      if (rec.sent) {
        translated.apply(esc, this.router);
        translated.apply(fresh, this.router);
        continue;
      }
      const { dels, ins, marks } = translated;
      for (const span of dels) esc.strike(this.router, span);
      const spans = through(dels);
      for (const span of spans) fresh.strike(this.router, span);
      const ops: Op[] = [];
      if (spans.length > 0) ops.push({ kind: "delete", spans });
      const marked: Op[] = [];
      for (const [key, value, keyed] of marks) {
        for (const span of keyed) esc.paint(this.router, span, key, named(value));
        const mapped = through(keyed);
        for (const span of mapped) fresh.paint(this.router, span, key, named(value));
        marked.push({ kind: "mark", key, value, spans: mapped });
      }
      const first = ins[0];
      if (first !== undefined) {
        for (const seg of ins) esc.place(this.router, new Seg(seg.run, seg.off, seg.len, seg.text));
        const at = esc.text.position(this.router, Key.char(first.run, first.off));
        const text = ins.map((seg) => seg.text).join("");
        const len = countScalars(text);
        const left = at > 0 ? fresh.text.at(at - 1) : undefined;
        const right = fresh.text.at(at);
        const made = mintRun(
          keyOf(left),
          keyOf(right),
          len,
          this.author,
          this.writer.tie,
          this.chars,
          this.router,
        );
        fresh.place(this.router, textSeg(made.run, made.off, text));
        let k = 0;
        for (const seg of ins)
          for (let j = 0; j < seg.len; j++) {
            now.set(`${runKey(seg.run)}|${seg.off + j}`, {
              run: made.run,
              off: made.off + k,
              len: 1,
            });
            k += 1;
          }
        ops.push({ kind: "insert", spans: [{ run: made.run, off: made.off, len }], text });
      }
      ops.push(...marked);
      rec.ops = ops;
    }
    if (esc.text.render() !== fresh.text.render() || section(esc) !== section(fresh))
      throw new EmbeddedInvariantError(
        "remint: the re-minted view differs from the translated one",
      );
  }
}

interface Checked {
  readonly converged: boolean;
  readonly dup: number;
  readonly lost: number;
  readonly extra: number;
  readonly inversions: number;
  readonly marks: Faults;
}

const check = (world: World, devices: readonly Dev[]): Checked => {
  const head = world.field.head();
  const text = head.text.render();
  const pos = new Map<number, number>();
  let dup = 0;
  let index = 0;
  for (const c of text) {
    if (pos.has(charId(c))) dup += 1;
    pos.set(charId(c), index++);
  }
  const expected = new Set(world.seedIds);
  for (const rec of world.applied) for (const id of rec.ins) expected.add(id);
  for (const rec of world.applied) for (const id of rec.del) expected.delete(id);
  let lost = 0;
  for (const id of expected) if (!pos.has(id)) lost += 1;
  let extra = 0;
  for (const id of pos.keys()) if (!expected.has(id)) extra += 1;
  let inversions = 0;
  for (const snap of world.snapshots) {
    let prev: number | undefined;
    for (const c of snap) {
      const at = pos.get(charId(c));
      if (at === undefined) continue;
      if (prev !== undefined && at < prev) inversions += 1;
      prev = at;
    }
  }
  const marked = section(head);
  let converged = true;
  for (const device of devices) {
    const view = device.view(world);
    converged &&= view.text.render() === text && section(view) === marked;
    converged &&= device.pending.length === 0;
  }
  const end = marksAgainst(world, head);
  const marks: Faults = {
    lost: end.lost + world.atFolds.lost,
    resurrected: end.resurrected + world.atFolds.resurrected,
    wrong: end.wrong + world.atFolds.wrong,
    extra: end.extra + world.atFolds.extra,
    marked: end.marked,
  };
  return { converged, dup, lost, extra, inversions, marks };
};

type Shape = "any" | "nest" | "prepend";

interface Config {
  readonly name: string;
  readonly devices: number;
  readonly steps: number;
  readonly runs: number;
  readonly bytes: number;
  readonly refuse: number;
  readonly maxIns: number;
  readonly maxDel: number;
  readonly seedLen: number;
  readonly shape: Shape;
}

const NONE = Number.MAX_SAFE_INTEGER;

const config = (
  name: string,
  devices: number,
  steps: number,
  runs: number,
  bytes: number,
  refuse: number,
  [maxIns, maxDel]: readonly [number, number],
  seedLen: number,
  shape: Shape,
): Config => ({ name, devices, steps, runs, bytes, refuse, maxIns, maxDel, seedLen, shape });

const CONFIGS: readonly Config[] = [
  config("single-char edits", 3, 120, 3, 96, 0.0, [1, 1], 6, "any"),
  config("single-char edits, refusals", 4, 160, 3, 96, 0.15, [1, 1], 6, "any"),
  config("multi-char inserts, single deletes", 3, 120, 3, 96, 0.1, [4, 1], 6, "any"),
  config("multi-char inserts and deletes", 3, 120, 3, 96, 0.1, [4, 4], 6, "any"),
  config("multi-char, run bound only", 4, 200, 4, NONE, 0.1, [3, 3], 8, "any"),
  config("multi-char, size bound only", 4, 200, NONE, 80, 0.1, [3, 3], 8, "any"),
  config("deep: 5 devices, 400 steps, runs 2", 5, 400, 2, NONE, 0.1, [3, 3], 4, "any"),
  config("deep: 5 devices, 400 steps, bytes 64", 5, 400, NONE, 64, 0.1, [3, 3], 4, "any"),
  config("deep: 2 devices, 600 steps, runs 3 and bytes 120", 2, 600, 3, 120, 0.2, [5, 5], 4, "any"),
  config("deep: single-char, 6 devices, 500 steps, runs 2", 6, 500, 2, 64, 0.1, [1, 1], 4, "any"),
  config("nest-then-delete: 4 devices, 400 steps, runs 3", 4, 400, 3, NONE, 0.1, [2, 3], 4, "nest"),
  config(
    "nest-then-delete: 3 devices, 400 steps, bytes 80",
    3,
    400,
    NONE,
    80,
    0.1,
    [2, 3],
    4,
    "nest",
  ),
  config(
    "prepend-at-top: 3 devices, 1,500 steps, bytes 64",
    3,
    1500,
    NONE,
    64,
    0.05,
    [4, 2],
    4,
    "prepend",
  ),
  config(
    "prepend-at-top: 4 devices, 1,500 steps, runs 2",
    4,
    1500,
    2,
    96,
    0.05,
    [4, 2],
    4,
    "prepend",
  ),
];

/** wmarkspike.md's mark rate a step. */
const MARKS = 0.15;
const MARK_KEYS = ["b", "i", "a"] as const;

const markStep = (d: Dev, world: World): void => {
  const n = d.len(world);
  const key = MARK_KEYS[world.random.below(MARK_KEYS.length)] ?? "b";
  const value =
    key === "a"
      ? world.random.next() < 0.3
        ? undefined
        : `u${world.random.below(4)}`
      : world.random.next() < 0.5
        ? true
        : undefined;
  const pos = world.random.below(Math.max(n, 1));
  d.mark(world, pos, 1 + world.random.below(6), key, value);
};

const fuzz = (seed: number, o: Config, marks: boolean): { world: World; checked: Checked } => {
  const world = new World(
    o.seedLen,
    { bytes: o.bytes, chars: NONE, runs: o.runs },
    new Random(seed),
    o.refuse,
  );
  const devices = Array.from({ length: o.devices }, (_, index) => new Dev(index + 1, world));
  const carets = devices.map(() => 0);
  for (let step = 0; step < o.steps; step++) {
    const which = world.random.below(devices.length);
    const d = devices[which];
    if (d === undefined) continue;
    if (marks && world.random.next() < MARKS) {
      markStep(d, world);
      continue;
    }
    const roll = world.random.next();
    if (o.shape === "nest" && roll < 0.55) {
      const n = d.len(world);
      const at = Math.min(carets[which] ?? 0, n);
      const inside = at > 0 && at < n;
      if (roll < 0.3 || n < 3) {
        d.kind(world, inside ? at : world.random.below(n + 1), 2);
        carets[which] = (inside ? at : 0) + 1;
      } else if (roll < 0.45) d.erase(world, Math.max(at - 2, 0), 1);
      else d.erase(world, Math.min(n - 1, at + 1), 1 + world.random.below(o.maxDel));
    } else if (o.shape === "prepend" && roll < 0.55) {
      if (roll < 0.45) d.kind(world, 0, 1 + world.random.below(o.maxIns));
      else {
        const n = d.len(world);
        const pos = world.random.below(n + 1);
        d.erase(world, pos, 1 + world.random.below(o.maxDel));
      }
    } else if (roll < 0.35) {
      const n = d.len(world);
      const pos = world.random.below(n + 1);
      d.kind(world, pos, 1 + world.random.below(o.maxIns));
    } else if (roll < 0.55) {
      const n = d.len(world);
      const pos = world.random.below(n + 1);
      d.erase(world, pos, 1 + world.random.below(o.maxDel));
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
  for (const d of devices) d.sync(world);
  return { world, checked: check(world, devices) };
};

const search = (o: Config, seeds: number, marks: boolean): Record<string, unknown> => {
  let failures = 0;
  let threw = 0;
  let first: string | null = null;
  const kinds = { converged: 0, dup: 0, lost: 0, extra: 0, inversions: 0 };
  const runs = { lost: 0, resurrected: 0, wrong: 0, extra: 0 };
  let [markOps, marked, walked] = [0, 0, 0];
  let [rekeys, byLevels, most, applied, sentDeepest, translated, bytes] = [0, 0, 0, 0, 0, 0, 0];
  const hash = { value: 0x811c9dc5 };
  for (let seed = 1; seed <= seeds; seed++) {
    let ran: { world: World; checked: Checked };
    try {
      ran = fuzz(seed, o, marks);
    } catch (error) {
      threw += 1;
      failures += 1;
      first ??= `seed ${seed}: ${errorMessage(error)}`;
      continue;
    }
    const field = ran.world.field;
    rekeys += field.rekeys;
    byLevels += field.byLevels;
    most = Math.max(most, field.rekeys);
    translated += field.translated;
    applied += ran.world.applied.length;
    sentDeepest = Math.max(sentDeepest, ran.world.sentDeepest);
    bytes += field.digest(hash);
    walked += field.walked;
    markOps += ran.world.applied.filter((rec) => rec.mark !== undefined).length;
    const c = ran.checked;
    marked += c.marks.marked;
    runs.lost += c.marks.lost > 0 ? 1 : 0;
    runs.resurrected += c.marks.resurrected > 0 ? 1 : 0;
    runs.wrong += c.marks.wrong > 0 ? 1 : 0;
    runs.extra += c.marks.extra > 0 ? 1 : 0;
    if (
      !c.converged ||
      c.dup > 0 ||
      c.lost > 0 ||
      c.extra > 0 ||
      c.inversions > 0 ||
      faulty(c.marks)
    ) {
      failures += 1;
      first ??= `seed ${seed}`;
      kinds.converged += c.converged ? 0 : 1;
      kinds.dup += c.dup > 0 ? 1 : 0;
      kinds.lost += c.lost > 0 ? 1 : 0;
      kinds.extra += c.extra > 0 ? 1 : 0;
      kinds.inversions += c.inversions > 0 ? 1 : 0;
    }
  }
  return {
    search: o.name,
    control: "none",
    seeds,
    failures,
    kinds,
    threw,
    first,
    rekeys,
    rekeysByLevelsOnly: byLevels,
    mostRekeysInARun: most,
    appliedRecords: applied,
    deepestKeySent: sentDeepest,
    mapsTranslatedThrough: translated,
    finalChunkBytes: bytes,
    segmentsWalked: walked,
    marks: marks
      ? {
          opsApplied: markOps,
          charKeysMarkedAtEnd: marked,
          runsLost: runs.lost,
          runsResurrected: runs.resurrected,
          runsWrong: runs.wrong,
          runsExtra: runs.extra,
        }
      : null,
    digest: hash.value.toString(16).padStart(8, "0"),
  };
};

const KEYS = ["bold", "italic", "link"] as const;

const shuffle = <T>(r: Random, items: T[]): void => {
  for (let at = items.length - 1; at >= 1; at--) {
    const other = r.below(at + 1);
    const a = items[at];
    const b = items[other];
    if (a === undefined || b === undefined) continue;
    items[at] = b;
    items[other] = a;
  }
};

/** Each typist's tie stands apart from {@link TIE}, the rows' own, as `typed` in
 * `bench/merge/src/merge/chunk/codec.rs`. */
const typed = (r: Random, router: Router): Text => {
  const text = new Text([textSeg([incElement(1)], 0, "seed")]);
  const counters: Counter[] = Array.from({ length: 8 }, () => ({ next: 1 }));
  for (let step = 0, steps = r.below(24); step < steps; step++) {
    const who = r.below(4);
    const deployed = r.next() < 0.25;
    const author = deployed ? Author.deployment(who * 40) : Author.device(who * 40);
    const counter = counters[who + (deployed ? 4 : 0)] ?? { next: 1 };
    const n = text.chars;
    const pos = r.below(n + 1);
    const len = 1 + r.below(3);
    const left = pos > 0 ? text.at(pos - 1) : undefined;
    const tie = new Tie(TIE.hi, (TIE.lo ^ (who + 1)) >>> 0);
    const made = mintRun(keyOf(left), keyOf(text.at(pos)), len, author, tie, counter, router);
    let letters = "";
    for (let at = 0; at < len; at++) letters += String.fromCharCode(97 + ((pos + at) % 26));
    text.place(router, textSeg(made.run, made.off, letters));
  }
  return text;
};

const stretches = (r: Random, chars: number): Stretch[] => {
  const held: Stretch[] = [];
  for (let step = 0, steps = r.below(6); step < steps; step++) {
    const start = r.below(chars);
    const len = 1 + r.below(Math.min(5, chars - start));
    const key = KEYS[r.below(KEYS.length)] ?? "bold";
    const value: Value = key === "link" ? `https://${r.below(3)}` : true;
    const overlaps = held.some(
      (each) => each.key === key && each.start < start + len && start < each.start + each.len,
    );
    if (!overlaps) held.push({ start, len, key, id: named(value) ?? 0 });
  }
  return held;
};

const split = (r: Random, held: readonly Stretch[]): Stretch[] => {
  const pieces: Stretch[] = [];
  for (const stretch of held) {
    let start = stretch.start;
    const end = stretch.start + stretch.len;
    while (start < end) {
      const len = 1 + r.below(end - start);
      pieces.push({ start, len, key: stretch.key, id: stretch.id });
      start += len;
    }
  }
  shuffle(r, pieces);
  return pieces;
};

const spans = (r: Random, text: Text): Span[] => {
  const out: Span[] = [];
  for (let step = 0, steps = 1 + r.below(3); step < steps; step++) {
    const span = text.at(r.below(text.chars));
    if (
      span !== undefined &&
      !out.some((each) => sameRun(each.run, span.run) && each.off === span.off)
    )
      out.push(span);
  }
  shuffle(r, out);
  return out;
};

const same = (a: Uint8Array, b: Uint8Array): boolean => Hex.encode(a) === Hex.encode(b);

const codecLine = (seed: number): Record<string, unknown> => {
  const r = new Random(seed);
  const router = new Router([{ inc: 1, version: 1, chars: 0 }]);
  const text = typed(r, router);
  const held = stretches(r, text.chars);
  const bytes = new Chunk(1, text, new Marks(split(r, held))).encode();
  if (!same(new Chunk(1, text, new Marks(held)).encode(), bytes))
    throw new EmbeddedInvariantError(`seed ${seed}: split stretches spelled apart from whole ones`);
  if (!same(Chunk.decode(bytes, 1).encode(), bytes))
    throw new EmbeddedInvariantError(`seed ${seed}: a chunk read back spelled apart`);
  const marked = spans(r, text).reverse();
  const at = r.below(text.chars + 1);
  const len = 1 + r.below(3);
  const left = at > 0 ? text.at(at - 1) : undefined;
  const made = mintRun(
    keyOf(left),
    keyOf(text.at(at)),
    len,
    Author.device(OWN),
    TIE,
    { next: 1 },
    router,
  );
  const inserted: Span[] = [{ run: made.run, off: made.off, len }];
  const deleted = spans(r, text);
  const ops: Op[] = [
    { kind: "delete", spans: deleted },
    { kind: "mark", key: "bold", value: r.next() < 0.5 ? true : undefined, spans: marked },
    {
      kind: "insert",
      text: "x".repeat(inserted.reduce((sum, span) => sum + span.len, 0)),
      spans: inserted,
    },
  ];
  const row = new Row(ops).encode(Row.OWN, TIE);
  if (!same(new Row(Row.decode(row, Row.OWN, TIE).ops).encode(Row.OWN, TIE), row))
    throw new EmbeddedInvariantError(`seed ${seed}: a row read back apart`);
  const entries: Entry[] = [
    { inc: 1, version: seed, chars: text.chars },
    { inc: 3, version: seed + 1, chars: 0 },
  ];
  const answer = new Answer(
    [
      { counter: seed, ops },
      { counter: -seed, ops: [] },
    ],
    entries,
  ).encode(TIE);
  if (!same(Answer.decode(answer, TIE).encode(TIE), answer))
    throw new EmbeddedInvariantError(`seed ${seed}: an answer read back apart`);
  return {
    codec: seed,
    chars: text.chars,
    stretches: held.length,
    markBytes: bytes.length - new Chunk(1, text).encode().length + 1,
    chunk: Hex.encode(bytes),
    row: Hex.encode(row),
    answer: Hex.encode(answer),
  };
};

/** The hostile span's length: bounded only by its message. */
const LENGTH = 1_000_000;

/** A container of 5 seed chars with a char typed after each, folded: 10 chars in 10 segments. */
const ten = (): World => {
  const world = new World(5, { bytes: NONE, chars: NONE, runs: NONE }, new Random(1), 0);
  const d = new Dev(1, world);
  for (const at of [1, 3, 5, 7, 9]) d.kind(world, at, 1);
  d.send(world, NONE);
  world.fold();
  return world;
};

const hostileRow = (world: World, op: Op): Record<string, unknown> => {
  const before = world.field.head();
  const [chars, segments] = [before.text.chars, before.text.segs.length];
  const walked = world.field.walked;
  try {
    world.field.fold([[writer(99), [op]]], world.writers);
  } catch (error) {
    return { chars, segments, error: errorMessage(error) };
  }
  const head = world.field.head();
  return {
    chars,
    segments,
    walked: world.field.walked - walked,
    charsAfter: head.text.chars,
    stretchesAfter: head.marks.stretches.length,
  };
};

const hostile = (): Record<string, unknown> => {
  const span: Span = { run: [incElement(1)], off: 0, len: LENGTH };
  return {
    hostile: LENGTH,
    delete: hostileRow(ten(), { kind: "delete", spans: [span] }),
    mark: hostileRow(ten(), { kind: "mark", key: "b", value: true, spans: [span] }),
  };
};

/** A chunk of two chars whose second holds six marks: its last stretch names entry 5 with 3 bytes
 * left, so an entry read as a count of what follows is refused. */
const shortLine = (): Record<string, unknown> => {
  const stretches: Stretch[] = [0, 1, 2, 3, 4, 5].map((at) => ({
    start: 1,
    len: 1,
    key: `k${at}`,
    id: at,
  }));
  const bytes = new Chunk(
    1,
    new Text([textSeg([incElement(1)], 0, "ab")]),
    new Marks(stretches),
  ).encode();
  if (!same(Chunk.decode(bytes, 1).encode(), bytes))
    throw new EmbeddedInvariantError("short: a chunk read back spelled apart");
  return { codec: "short", chunk: Hex.encode(bytes) };
};

export class ChunkParity {
  /** Prints the lines; false when a search failed. */
  static run(this: void, args: readonly string[]): boolean {
    const [command, seeds = "0", flag] = args;
    if (command === "codec") {
      for (let seed = 1; seed <= 64; seed++)
        process.stdout.write(`${JSON.stringify(codecLine(seed))}\n`);
      process.stdout.write(`${JSON.stringify(shortLine())}\n`);
      return true;
    }
    if (command === "ahead") return Aheads.run();
    if (command === "lists") return Lists.run(Number(seeds));
    if (command === "trees") return flag === undefined && Trees.run(Number(seeds));
    if (command === "keyed") return Keyed.run(Number(seeds));
    if (command === "keyedhostile") return Keyed.hostile();
    if (command === "kinds") return Kinds.run(Number(seeds));
    if (command === "mirror") return Mirror.run(Number(seeds));
    if (command === "oracle") return Oracle.run(seeds, flag);
    if (command === "hostile") {
      process.stdout.write(`${JSON.stringify(hostile())}\n`);
      return true;
    }
    if (flag !== undefined) return false;
    const marks = command === "marks";
    let failed = 0;
    for (const o of CONFIGS) {
      const line = search(o, Number(seeds), marks);
      failed += Number(line.failures);
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
    return failed === 0;
  }
}
