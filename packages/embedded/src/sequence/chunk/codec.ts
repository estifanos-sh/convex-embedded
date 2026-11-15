/**
 * The chunk codec (keys.md, wmarkspike.md, build3.md §9):
 *
 * ```text
 * chunk    = writers | segments | marks | text
 * writers  = uv(n) writer*                       -- 17 bytes each, once a chunk
 * segments = uv(n) segment*
 * segment  = uv(shared) uv(more) element* zig(offset) uv(length)
 * marks    = uv(entries) [entry* uv(stretches) stretch*]   -- 0: no marks, 1 B
 * text     = lp(the chunk's chars)
 * ```
 *
 * A segment spells only the elements its run does not share with the run before it; a run's
 * incarnation is the chunk's and is not spelled. A place is `uv(0) uv(inc)` for an escape or
 * `uv(position + 1) uv(writer << 1 | deployment)`. Its offset is the gap from the segment before
 * when the run is the same. A span is spelled by the same element codec, its incarnation included
 * and its offset whole, so spans stand in any offset order (spikes-review F12).
 * `crates/sequence/src/chunk/codec.rs` is the same.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { WRITER, Writer } from "../id";
import { Author, type El, Element, type Inc, type Run, Runs } from "./key";
import { Marks } from "./marks";
import { Scalars, Seg, type Span, Text } from "./text";

/** The writers one message names, each once, which its runs spell by index. */
export class Spelling {
  readonly #writers: Writer[] = [];
  readonly #index = new Map<string, number>();

  #slot(writer: Writer): number {
    const held = this.#index.get(writer.hex);
    if (held !== undefined) return held;
    const slot = this.#writers.length;
    this.#writers.push(writer);
    this.#index.set(writer.hex, slot);
    return slot;
  }

  writers(out: Bytes): void {
    out.count(this.#writers.length);
    for (const writer of this.#writers) out.raw(writer.bytes);
  }

  static read(this: void, reader: Reader): Spelling {
    const spelling = new Spelling();
    const n = reader.count();
    for (let at = 0; at < n; at++) spelling.#writers.push(new Writer(reader.take(WRITER).slice()));
    return spelling;
  }

  #element(out: Bytes, element: El): void {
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
      case "at":
        out.u32(element.position + 1);
        out.u32(
          ((this.#slot(element.author.writer) << 1) |
            (element.author.minter === "deployment" ? 1 : 0)) >>>
            0,
        );
    }
  }

  #readElement(reader: Reader, index: number): El {
    if (index === 0) return Element.inc(reader.u32());
    if (index % 2 === 1) return Element.off(reader.i64());
    const place = reader.u32();
    if (place === 0) return { kind: "escape", inc: reader.u32() };
    const slot = reader.u32();
    const writer = this.#writers[slot >>> 1] ?? reader.refuse("a writer the message names");
    return {
      kind: "at",
      position: place - 1,
      author: new Author(writer, (slot & 1) === 1 ? "deployment" : "device"),
    };
  }

  /** A run against the one before it, from element `from`. */
  #run(out: Bytes, run: Run, prev: Run | undefined, from: number): boolean {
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
    for (const element of tail.slice(shared)) this.#element(out, element);
    return prev !== undefined && shared === before.length && shared === tail.length;
  }

  #readRun(reader: Reader, prev: Run | undefined, head: readonly El[]): [Run, boolean] {
    const shared = reader.count();
    const more = reader.count();
    const from = head.length;
    const before = prev === undefined ? [] : prev.slice(from);
    if (shared > before.length) reader.refuse("a run sharing what the one before it holds");
    if (prev !== undefined && more === 0 && shared === before.length) return [prev, true];
    const run: El[] = [...head, ...before.slice(0, shared)];
    for (let at = 0; at < more; at++) run.push(this.#readElement(reader, run.length));
    return [run, false];
  }

  /** A chunk's or a map's segments, its incarnation not spelled. */
  segments(segs: readonly Seg[]): Uint8Array {
    const out = new Bytes();
    out.count(segs.length);
    let prev: Seg | undefined;
    for (const seg of segs) {
      const same = this.#run(out, seg.run, prev?.run, 1);
      out.i64(same && prev !== undefined ? seg.off - prev.end : seg.off);
      out.count(seg.len);
      prev = seg;
    }
    return out.finish();
  }

  /** Segments {@link segments} wrote, their text empty. */
  readSegments(reader: Reader, inc: Inc): Seg[] {
    const n = reader.count();
    const head = [Element.inc(inc)];
    const segs: Seg[] = [];
    for (let at = 0; at < n; at++) {
      const prev = segs[segs.length - 1];
      const [run, same] = this.#readRun(reader, prev?.run, head);
      const raw = reader.i64();
      const off = same && prev !== undefined ? prev.end + raw : raw;
      segs.push(new Seg(run, off, reader.count(), ""));
    }
    return segs;
  }

  spans(out: Bytes, spans: readonly Span[]): void {
    out.count(spans.length);
    let prev: Span | undefined;
    for (const span of spans) {
      this.#run(out, span.run, prev?.run, 0);
      out.i64(span.off);
      out.count(span.len);
      prev = span;
    }
  }

  readSpans(reader: Reader): Span[] {
    const n = reader.count();
    const spans: Span[] = [];
    for (let at = 0; at < n; at++) {
      const [run] = this.#readRun(reader, spans[spans.length - 1]?.run, []);
      const off = reader.i64();
      spans.push({ run, off, len: reader.count() });
    }
    return spans;
  }
}

/** One chunk: an incarnation's live text and its marks. */
export class Chunk {
  constructor(
    readonly inc: Inc,
    public text: Text,
    public marks: Marks = new Marks([]),
  ) {}

  /** Its bytes; a mark section that names a char it does not hold is refused. */
  write(out: Bytes): void {
    const spelling = new Spelling();
    const body = spelling.segments(this.text.segs);
    spelling.writers(out);
    out.raw(body);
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
    const spelling = Spelling.read(reader);
    const segs = spelling.readSegments(reader, inc);
    let chars = 0;
    for (const seg of segs) chars += seg.len;
    const marks = Marks.read(reader, chars);
    let rest = reader.str();
    for (const seg of segs) {
      const cut = Scalars.unit(rest, seg.len);
      seg.text = rest.slice(0, cut);
      if (Scalars.count(seg.text) !== seg.len) reader.refuse("a text as long as its segments");
      rest = rest.slice(cut);
    }
    if (rest.length > 0) reader.refuse("a text as long as its segments");
    return new Chunk(inc, new Text(segs), marks);
  }

  static decode(this: void, bytes: Uint8Array, inc: Inc): Chunk {
    const reader = new Reader(bytes);
    const chunk = Chunk.read(reader, inc);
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
    return new Chunk(this.inc, this.text.clone(), this.marks);
  }
}
