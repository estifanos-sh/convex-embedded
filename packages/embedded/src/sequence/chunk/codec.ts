/** {@link Table} */

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Item } from "./items";
import {
  type El,
  type Inc,
  OWN,
  type Run,
  type Who,
  incElement,
  offElement,
  sameElement,
} from "./key";
import { Author } from "./author";
import { Marks } from "./marks";
import { indexed, Names } from "./names";
import type { Tie } from "./tie";
import { Parcel } from "./parcel";
import { type Span, Text } from "./text";
import { countScalars, scalarUnit } from "./scalars";
import { Seg } from "./seg";
import type { Named as Table } from "../../../../../docs/spec/fields/ids.yaml";
import type { Ahead } from "../../../../../docs/spec/sync/peers.yaml";

const POSITIONS = 2 ** 28;
const INDEXES = 2 ** 32;

export function nameTable(places: number, own: Tie): Names {
  return new Names(places, places, own);
}

function writeElement(out: Bytes, element: El, names: Names): void {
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
      writeSlot(out, author, names);
      names.write(out, writerName(author.who, names), element.tie);
    }
  }
}

function writerName(who: Who, names: Names): number {
  return typeof who === "number" ? who + names.past : who.named;
}

export function writeSlot(out: Bytes, author: Author, names: Names): void {
  const who = author.who;
  if (typeof who !== "number" && who.named >= names.names)
    throw new EmbeddedInvariantError(
      `sequence: a name at place ${who.named}, past the table its bytes name`,
    );
  out.u64(BigInt(writerName(who, names) * 2 + (author.minter === "deployment" ? 1 : 0)));
}

export function readSlot(reader: Reader, names: Names): Author {
  const slot = Number(reader.u64());
  const writer = Math.floor(slot / 2);
  if (writer >= names.names && (writer < names.past || writer - names.past >= INDEXES))
    reader.refuse("a writer the field's dictionary indexes");
  const who: Who = writer < names.names ? { named: writer } : writer - names.past;
  return new Author(who, slot % 2 === 1 ? "deployment" : "device");
}

function readElement(reader: Reader, index: number, names: Names): El {
  if (index === 0) return incElement(reader.u32());
  if (index % 2 === 1) return offElement(reader.i64());
  const place = reader.u32();
  if (place === 0) return { kind: "escape", inc: reader.u32() };
  if (place > POSITIONS) reader.refuse("a position below 2^28");
  const author = readSlot(reader, names);
  const tie = names.read(reader, writerName(author.who, names));
  return { kind: "at", position: place - 1, author, tie };
}

export function writeRun(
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
    if (a === undefined || b === undefined || !sameElement(a, b)) break;
    shared += 1;
  }
  out.count(shared);
  out.count(tail.length - shared);
  for (const element of tail.slice(shared)) writeElement(out, element, names);
  return prev !== undefined && shared === before.length && shared === tail.length;
}

export function readRun(
  reader: Reader,
  prev: Run | undefined,
  head: readonly El[],
  names: Names,
): [Run, boolean] {
  const shared = reader.u32();
  const more = reader.count();
  const from = head.length;
  const before = prev === undefined ? [] : prev.slice(from);
  if (shared > before.length) reader.refuse("a run sharing what the one before it holds");
  if (prev !== undefined && more === 0 && shared === before.length) return [prev, true];
  const run: El[] = [...head, ...before.slice(0, shared)];
  for (let at = 0; at < more; at++) run.push(readElement(reader, run.length, names));
  return [run, false];
}

export function writeSegments(out: Bytes, segs: readonly Seg[], names = indexed()): void {
  out.count(segs.length);
  let prev: Seg | undefined;
  for (const seg of segs) {
    const same = writeRun(out, seg.run, prev?.run, 1, names);
    out.i64(same && prev !== undefined ? seg.off - prev.end : seg.off);
    out.count(seg.len);
    prev = seg;
  }
}

export function readSegments(reader: Reader, inc: Inc, names = indexed()): Seg[] {
  const n = reader.count();
  const head = [incElement(inc)];
  const segs: Seg[] = [];
  for (let at = 0; at < n; at++) {
    const prev = segs[segs.length - 1];
    const [run, same] = readRun(reader, prev?.run, head, names);
    const raw = reader.i64();
    const off = same && prev !== undefined ? prev.end + raw : raw;
    segs.push(new Seg(run, off, reader.u32(), ""));
  }
  return segs;
}

export function writeSpans(out: Bytes, spans: readonly Span[], names: Names): void {
  out.count(spans.length);
  let prev: Span | undefined;
  for (const span of spans) {
    writeRun(out, span.run, prev?.run, 0, names);
    out.i64(span.off);
    out.count(span.len);
    prev = span;
  }
}

export function readSpans(reader: Reader, names: Names): Span[] {
  const n = reader.count();
  const spans: Span[] = [];
  for (let at = 0; at < n; at++) {
    const [run] = readRun(reader, spans[spans.length - 1]?.run, [], names);
    const off = reader.i64();
    spans.push({ run, off, len: reader.u32() });
  }
  return spans;
}

export class Chunk {
  /** {@link Ahead} */
  constructor(
    readonly inc: Inc,
    public text: Text,
    public marks: Marks = new Marks([]),
    public items?: Item[],
    public ahead: Text = new Text(),
  ) {}

  static list(inc: Inc, keys: Text, items: Item[]): Chunk {
    return new Chunk(inc, keys, new Marks([]), items);
  }

  write(out: Bytes): void {
    const names = indexed();
    writeSegments(out, this.text.segs, names);
    if (this.items !== undefined) {
      for (const item of this.items)
        (item instanceof Parcel ? item : new Parcel(item.id, item, item.keyed)).write(out);
      return;
    }
    writeSegments(out, this.ahead.segs, names);
    this.marks.write(out, this.text.chars);
    out.str(this.text.render());
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  static read(reader: Reader, inc: Inc): Chunk {
    const names = indexed();
    const segs = readSegments(reader, inc, names);
    let chars = 0;
    for (const seg of segs) chars += seg.len;
    const ahead = new Text(readSegments(reader, inc, names));
    const marks = Marks.read(reader, chars);
    let rest = reader.str();
    for (const seg of segs) {
      const cut = scalarUnit(rest, seg.len);
      seg.text = rest.slice(0, cut);
      if (countScalars(seg.text) !== seg.len) reader.refuse("a text as long as its segments");
      rest = rest.slice(cut);
    }
    if (rest.length > 0) reader.refuse("a text as long as its segments");
    return new Chunk(inc, new Text(segs), marks, undefined, ahead);
  }

  static decode(bytes: Uint8Array, inc: Inc): Chunk {
    return Reader.whole(bytes, (reader) => Chunk.read(reader, inc));
  }

  static readList(reader: Reader, inc: Inc): Chunk {
    const segs = readSegments(reader, inc);
    let n = 0;
    for (const seg of segs) n += seg.len;
    const items: Item[] = [];
    for (let at = 0; at < n; at++) items.push(Parcel.read(reader));
    return Chunk.list(inc, new Text(segs), items);
  }

  static decodeList(bytes: Uint8Array, inc: Inc): Chunk {
    return Reader.whole(bytes, (reader) => Chunk.readList(reader, inc));
  }
}
