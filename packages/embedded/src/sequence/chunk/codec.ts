/**
 * The chunk codec (keys.md, wmarkspike.md, build3.md §9):
 *
 * ```text
 * chunk    = segments | ahead | marks | text
 *          | segments | items                     -- a list's (`items.ts`, `parcel.ts`)
 * ahead    = segments                            -- keys kept ahead of their insert; 0: none, 1 B
 * segments = uv(n) segment*
 * segment  = uv(shared) uv(more) element* zig(offset) uv(length)
 * marks    = uv(entries) [entry* uv(stretches) stretch*]   -- 0: no marks, 1 B
 * text     = lp(the chunk's chars)
 * ```
 *
 * A segment spells only the elements its run does not share with the run before it; a run's
 * incarnation is the chunk's and is not spelled. A place is `uv(0) uv(inc)` for an escape or
 * `uv(position + 1) uv(writer << 1 | deployment) [raw(tie 8)]`, its writer the place of a name
 * (`key.ts`, Who) below the call's table's length and the index in the field's dictionary past it
 * (`writers.ts`, {@link Table}), its writer's tie spelled the first time its section names the
 * writer and never for a row's own (`names.ts`). A position is below 2^28. A chunk, an index or a
 * map names no writer by name and spells an index plus one, as a call whose table holds its own
 * writer alone does; a row names its own writer place 0, every place of its writer's tie. Its offset is the
 * gap from the segment before when the run is the same. A span is spelled by the same element
 * codec, its incarnation included and its offset whole, so spans stand in any offset order
 * (spikes-review F12). `crates/sequence/src/chunk/codec.rs` is the same.
 */

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Item } from "./items";
import { Author, type El, Element, type Inc, OWN, type Run, Runs, type Who } from "./key";
import { Marks } from "./marks";
import { indexed, Names } from "./names";
import type { Tie } from "./tie";
import type { Router } from "./router";
import { Parcel } from "./parcel";
import { Scalars, Seg, type Span, Text } from "./text";
import type { Named as Table } from "../../../../../docs/spec/fields/ids.yaml";
import type { Ahead } from "../../../../../docs/spec/sync/peers.yaml";

/** Positions a place may take: 7 bits a level to 28 (`mint.ts`). */
const POSITIONS = 2 ** 28;

export class Spelling {
  /** A record's, against a call's table of `places` names, its writer's tie `own`. */
  static table(this: void, places: number, own: Tie): Names {
    return new Names(places, places, own);
  }

  static #element(out: Bytes, element: El, names: Names): void {
    switch (element.kind) {
      case "inc":
        out.u32(element.inc);
        return;
      case "off":
        out.i64(element.off);
        return;
      case "escape":
        out.u32(0);
        out.u32(element.inc);
        return;
      case "at": {
        out.u32(element.position + 1);
        const author =
          names.own?.equal(element.tie) === true && names.names > 0
            ? new Author(OWN, element.author.minter)
            : element.author;
        Spelling.slot(out, author, names);
        names.write(out, Spelling.#writer(author.who, names), element.tie);
      }
    }
  }

  static #writer(who: Who, names: Names): number {
    return typeof who === "number" ? who + names.past : who.named;
  }

  /** An author as a place spells it: `writer << 1 | deployment`, its writer the place of a name
   * below the table `names` holds and an index past it. A name the table does not hold is
   * refused, for its place would read back as an index. */
  static slot(this: void, out: Bytes, author: Author, names: Names): void {
    const who = author.who;
    if (typeof who !== "number" && who.named >= names.names)
      throw new EmbeddedInvariantError(
        `sequence: a name at place ${who.named}, past the table its bytes name`,
      );
    out.u32(Spelling.#writer(who, names) * 2 + (author.minter === "deployment" ? 1 : 0));
  }

  static readSlot(this: void, reader: Reader, names: Names): Author {
    const slot = reader.u32();
    const writer = Math.floor(slot / 2);
    if (writer >= names.names && writer < names.past)
      reader.refuse("a writer the field's dictionary indexes");
    const who: Who = writer < names.names ? { named: writer } : writer - names.past;
    return new Author(who, slot % 2 === 1 ? "deployment" : "device");
  }

  static #readElement(reader: Reader, index: number, names: Names): El {
    if (index === 0) return Element.inc(reader.u32());
    if (index % 2 === 1) return Element.off(reader.i64());
    const place = reader.u32();
    if (place === 0) return { kind: "escape", inc: reader.u32() };
    if (place > POSITIONS) reader.refuse("a position below 2^28");
    const author = Spelling.readSlot(reader, names);
    const tie = names.read(reader, Spelling.#writer(author.who, names));
    return { kind: "at", position: place - 1, author, tie };
  }

  /** A run against the one before it, from element `from`. */
  static run(
    this: void,
    out: Bytes,
    run: Run,
    prev: Run | undefined,
    from: number,
    names: Names,
  ): boolean {
    const tail = run.slice(from);
    const before = prev === undefined ? [] : prev.slice(from);
    let shared = 0;
    while (shared < tail.length && shared < before.length) {
      const a = tail[shared];
      const b = before[shared];
      if (a === undefined || b === undefined || !Element.equal(a, b)) break;
      shared += 1;
    }
    out.count(shared);
    out.count(tail.length - shared);
    for (const element of tail.slice(shared)) Spelling.#element(out, element, names);
    return prev !== undefined && shared === before.length && shared === tail.length;
  }

  static readRun(
    this: void,
    reader: Reader,
    prev: Run | undefined,
    head: readonly El[],
    names: Names,
  ): [Run, boolean] {
    // An element count, not bytes: a run sharing its whole prefix spells none of it.
    const shared = reader.u32();
    const more = reader.count();
    const from = head.length;
    const before = prev === undefined ? [] : prev.slice(from);
    if (shared > before.length) reader.refuse("a run sharing what the one before it holds");
    if (prev !== undefined && more === 0 && shared === before.length) return [prev, true];
    const run: El[] = [...head, ...before.slice(0, shared)];
    for (let at = 0; at < more; at++) run.push(Spelling.#readElement(reader, run.length, names));
    return [run, false];
  }

  /** A chunk's or a map's segments, its incarnation not spelled, each tie once through `names`. */
  static segments(this: void, out: Bytes, segs: readonly Seg[], names = indexed()): void {
    out.count(segs.length);
    let prev: Seg | undefined;
    for (const seg of segs) {
      const same = Spelling.run(out, seg.run, prev?.run, 1, names);
      out.i64(same && prev !== undefined ? seg.off - prev.end : seg.off);
      out.count(seg.len);
      prev = seg;
    }
  }

  /** Segments {@link segments} wrote, their text empty. */
  static readSegments(this: void, reader: Reader, inc: Inc, names = indexed()): Seg[] {
    const n = reader.count();
    const head = [Element.inc(inc)];
    const segs: Seg[] = [];
    for (let at = 0; at < n; at++) {
      const prev = segs[segs.length - 1];
      const [run, same] = Spelling.readRun(reader, prev?.run, head, names);
      const raw = reader.i64();
      const off = same && prev !== undefined ? prev.end + raw : raw;
      // A length, not a count of items after it: a map's segments carry no text.
      segs.push(new Seg(run, off, reader.u32(), ""));
    }
    return segs;
  }

  static spans(this: void, out: Bytes, spans: readonly Span[], names: Names): void {
    out.count(spans.length);
    let prev: Span | undefined;
    for (const span of spans) {
      Spelling.run(out, span.run, prev?.run, 0, names);
      out.i64(span.off);
      out.count(span.len);
      prev = span;
    }
  }

  static readSpans(this: void, reader: Reader, names: Names): Span[] {
    const n = reader.count();
    const spans: Span[] = [];
    for (let at = 0; at < n; at++) {
      const [run] = Spelling.readRun(reader, spans[spans.length - 1]?.run, [], names);
      const off = reader.i64();
      // A length, not a count of items after it: a final delete's span names chars the message
      // does not carry.
      spans.push({ run, off, len: reader.u32() });
    }
    return spans;
  }
}

const unlisted = (): never => {
  throw new EmbeddedInvariantError("sequence: a list's op on a chunk that holds no items");
};

/** One chunk: an incarnation's live text and its marks, or a list's keys and their items, its
 * segments then holding no text. */
export class Chunk {
  /** `ahead`: the chars a delete named ahead of the insert that holds them, in key order, of the
   * chunk's own incarnation, none a char it holds and none sorting inside another ({@link Ahead});
   * their segments hold no text. */
  constructor(
    readonly inc: Inc,
    public text: Text,
    public marks: Marks = new Marks([]),
    public items?: Item[],
    public ahead: Text = new Text(),
  ) {}

  /** A list chunk: `keys`' segments, one key a position of `items`. */
  static list(this: void, inc: Inc, keys: Text, items: Item[]): Chunk {
    return new Chunk(inc, keys, new Marks([]), items);
  }

  /** Places items at the keys of `keys`, a segment holding no text; a key held already is left as
   * it is. Answers whether it placed them. */
  put(router: Router, keys: Seg, items: readonly Item[]): boolean {
    const list = this.items ?? unlisted();
    const at = this.text.place(router, keys);
    if (at === undefined) return false;
    if (at > list.length)
      throw new EmbeddedInvariantError("sequence: a chunk's items as many as its keys");
    const after = list.splice(at);
    for (const item of items)
      list.push(item instanceof Parcel ? item : new Parcel(item.id, item, item.keyed));
    for (const item of after) list.push(item);
    return true;
  }

  /** The item at `key`, taken out with its key; none when no item stands there. */
  take(router: Router, key: Span): Item | undefined {
    const list = this.items ?? unlisted();
    const piece = this.text.strike(router, key).pieces[0];
    if (piece === undefined) return undefined;
    if (piece.at >= list.length) unlisted();
    return list.splice(piece.at, 1)[0];
  }

  /** The item at `key`, if one stands there. */
  item(router: Router, key: Span): Item | undefined {
    const list = this.items ?? unlisted();
    const piece = this.text.held(router, key).pieces[0];
    return piece === undefined ? undefined : list[piece.at];
  }

  /** Places an insert's chars, unmarked: a char an ahead span names is not placed and leaves the
   * span, and the rest is placed in the parts {@link Text.cut} makes. Answers whether it placed
   * any. */
  place(router: Router, ins: Seg): boolean {
    if (this.ahead.segs.length === 0) return this.#fitted(router, ins);
    const span = { run: ins.run, off: ins.off, len: ins.len };
    const held = this.ahead.held(router, span);
    if (held.pieces.length === 0) return this.#fitted(router, ins);
    const gaps = this.ahead.gaps(span, held);
    this.ahead.remove(held);
    let placed = false;
    for (const [lo, hi] of gaps)
      placed = this.#fitted(router, ins.part(lo - ins.off, hi - ins.off)) || placed;
    return placed;
  }

  #fitted(router: Router, ins: Seg): boolean {
    let placed = false;
    let rest: Seg | undefined = ins;
    while (rest !== undefined) {
      const whole: Seg = rest;
      const cut = this.text.cut(router, whole);
      rest = cut < whole.len ? whole.part(cut, whole.len) : undefined;
      const part = cut < whole.len ? whole.part(0, cut) : whole;
      const n = part.len;
      const at = this.text.place(router, part);
      if (at === undefined) continue;
      this.marks = this.marks.open(at, n);
      placed = true;
    }
    return placed;
  }

  /** Drops the chars of a span it holds, and their marks with them. Answers the segments its walk
   * read. */
  strike(router: Router, span: Span): number {
    const held = this.text.strike(router, span);
    for (let at = held.pieces.length - 1; at >= 0; at--) {
      const piece = held.pieces[at];
      if (piece !== undefined) this.marks = this.marks.close(piece.at, piece.len);
    }
    return held.walked;
  }

  /** A delete that may fold before the insert of what it names ({@link Ahead}): drops what it
   * holds of `span`, and keeps the rest ahead for that insert. Answers the segments its walk read
   * and the chars it kept that it did not keep already. */
  defer(router: Router, span: Span): readonly [number, number] {
    const held = this.text.held(router, span);
    const gaps = this.text.gaps(span, held);
    this.text.remove(held);
    for (let at = held.pieces.length - 1; at >= 0; at--) {
      const piece = held.pieces[at];
      if (piece !== undefined) this.marks = this.marks.close(piece.at, piece.len);
    }
    let kept = 0;
    for (const [lo, hi] of gaps) {
      const len = hi - lo;
      const gap = { run: span.run, off: lo, len };
      let had = 0;
      for (const piece of this.ahead.strike(router, gap).pieces) had += piece.len;
      kept += Math.max(len - had, 0);
      this.keep(router, new Seg(span.run, lo, len, ""));
    }
    return [held.walked, kept];
  }

  /** Keeps `seg`'s keys ahead, in the parts {@link Text.cut} makes against what it keeps
   * already. */
  keep(router: Router, seg: Seg): void {
    let rest: Seg | undefined = seg;
    while (rest !== undefined) {
      const whole: Seg = rest;
      const cut = this.ahead.cut(router, whole);
      rest = cut < whole.len ? whole.part(cut, whole.len) : undefined;
      this.ahead.place(router, cut < whole.len ? whole.part(0, cut) : whole);
    }
  }

  /** The ids of mark `key`'s stretches that touch or cover the chars of a span it holds, by
   * start. */
  touching(router: Router, span: Span, key: string): number[] {
    const held = this.text.held(router, span);
    return this.marks.touching(
      held.pieces.map((piece) => [piece.at, piece.len] as const),
      key,
    );
  }

  /** The chars of a span it holds take the value of `id` under mark `key`, or lose the key when
   * there is none. Answers the segments its walk read. */
  paint(router: Router, span: Span, key: string, id: number | undefined): number {
    const held = this.text.held(router, span);
    this.marks = this.marks.paint(
      held.pieces.map((piece) => [piece.at, piece.len] as const),
      key,
      id,
    );
    return held.walked;
  }

  /** Its bytes; a mark section that names a char it does not hold is refused. */
  write(out: Bytes): void {
    const names = indexed();
    Spelling.segments(out, this.text.segs, names);
    if (this.items !== undefined) {
      for (const item of this.items)
        (item instanceof Parcel ? item : new Parcel(item.id, item, item.keyed)).write(out);
      return;
    }
    Spelling.segments(out, this.ahead.segs, names);
    this.marks.write(out, this.text.chars);
    out.str(this.text.render());
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  /** A chunk {@link write} wrote, of incarnation `inc`; it reads alone, and what follows it is the
   * caller's. */
  static read(this: void, reader: Reader, inc: Inc): Chunk {
    const names = indexed();
    const segs = Spelling.readSegments(reader, inc, names);
    let chars = 0;
    for (const seg of segs) chars += seg.len;
    const ahead = new Text(Spelling.readSegments(reader, inc, names));
    const marks = Marks.read(reader, chars);
    let rest = reader.str();
    for (const seg of segs) {
      const cut = Scalars.unit(rest, seg.len);
      seg.text = rest.slice(0, cut);
      if (Scalars.count(seg.text) !== seg.len) reader.refuse("a text as long as its segments");
      rest = rest.slice(cut);
    }
    if (rest.length > 0) reader.refuse("a text as long as its segments");
    return new Chunk(inc, new Text(segs), marks, undefined, ahead);
  }

  static decode(this: void, bytes: Uint8Array, inc: Inc): Chunk {
    const reader = new Reader(bytes);
    const chunk = Chunk.read(reader, inc);
    reader.finish();
    return chunk;
  }

  /** A list chunk {@link write} wrote, of incarnation `inc`. */
  static readList(this: void, reader: Reader, inc: Inc): Chunk {
    const segs = Spelling.readSegments(reader, inc);
    let n = 0;
    for (const seg of segs) n += seg.len;
    const items: Item[] = [];
    for (let at = 0; at < n; at++) items.push(Parcel.read(reader));
    return Chunk.list(inc, new Text(segs), items);
  }

  static decodeList(this: void, bytes: Uint8Array, inc: Inc): Chunk {
    const reader = new Reader(bytes);
    const chunk = Chunk.readList(reader, inc);
    reader.finish();
    return chunk;
  }

  /** Its runs, and its deepest key's levels: what the run bound counts (k4fix.md, fix 2). */
  get runs(): readonly [number, number] {
    let deep = 0;
    for (const seg of this.text.segs) deep = Math.max(deep, Runs.levels(seg.run));
    return [this.text.segs.length, deep];
  }

  clone(): Chunk {
    return new Chunk(
      this.inc,
      this.text.clone(),
      this.marks,
      this.items?.map((item) =>
        item instanceof Parcel
          ? item.named(item.id)
          : { id: item.id, value: item.value, keyed: item.keyed?.clone() },
      ),
      this.ahead.clone(),
    );
  }
}
