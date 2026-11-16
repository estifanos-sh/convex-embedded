/**
 * The fold, view and diff of a container of any kind, over its chunks (build2.md §6, build3.md
 * §8). A fold step reads chunks through a {@link Chunks} reader, so a kind whose op reaches past
 * its own chunk (a mark across chunks, a list move, a tree's ancestor walk) reads them the same
 * way. Text and rich text (`marks`, text with its marks) are built here; every other kind refuses,
 * so nothing passes as folded that was not. `crates/sequence/src/chunk/fold.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Chunk } from "./codec";
import { type Author, Element, type Inc, Key, type Run, Runs } from "./key";
import { KeyMap, type KeyMaps, type Moved } from "./map";
import { Marks, type Stretch } from "./marks";
import { type Counter, Mint } from "./mint";
import type { Op } from "./op";
import type { Entry, Router } from "./router";
import { Scalars, Seg, type Span, Text } from "./text";
import type { Paged } from "../../../../../docs/spec/fields/log.yaml";

export type Content = "text" | "marks" | "list" | "tree" | "keyed";

const unbuilt = (content: Content): never => {
  throw new EmbeddedInvariantError(`sequence: the chunk fold does not fold ${content} yet`);
};

/** What a fold reads a container's chunks through. */
export interface Chunks {
  read(inc: Inc): Chunk;
}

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
      from += n;
      done += n;
    }
  }
  const made = incs.map((inc, index) => {
    const text = texts[index] ?? "";
    const segs = text.length === 0 ? [] : [Seg.of([Element.inc(inc)], 0, text)];
    const lo = index === 0 ? 0 : cut;
    const hi = index === 0 ? cut : total;
    return new Chunk(inc, new Text(segs), slice(chunk.marks, lo, hi));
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

  constructor(
    readonly content: Content,
    readonly router: Router,
    readonly maps: KeyMaps,
    readonly reader: Chunks,
  ) {}

  /** A chunk of the container, read once a fold. */
  chunk(inc: Inc): Chunk {
    const held = this.#held.get(inc);
    if (held !== undefined) return held;
    this.router.rank(inc);
    const chunk = this.reader.read(inc);
    this.#reads += 1;
    this.#held.set(inc, chunk);
    this.#touched.push(inc);
    return chunk;
  }

  /** A span of a record by the writer of index `own`, in the keys of the standing incarnations. */
  current(span: Span, own: number): Span[] {
    return this.maps.current(
      { run: Runs.resolve(span.run, own), off: span.off, len: span.len },
      Number.MAX_SAFE_INTEGER,
      this.#translated,
    );
  }

  /** One op of a record by the writer of index `own`, in commit order. */
  step(op: Op, own: number): void {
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
    }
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
    return {
      router: this.router,
      chunks,
      maps,
      reads: this.#reads,
      translated: this.#translated.size,
      byLevels,
      walked: this.#walked,
    };
  }

  /** A container's value, from its chunks in router order. */
  static render(this: void, content: Content, chunks: readonly Chunk[]): string {
    if (content !== "text") unbuilt(content);
    let out = "";
    for (const chunk of chunks) out += chunk.text.render();
    return out;
  }

  /** The ops that take `view` to `written`, minted under `author`'s `counter`: the chars between
   * their common prefix and suffix deleted, and `written`'s middle inserted between the two. */
  static diff(
    this: void,
    content: Content,
    view: Text,
    written: string,
    author: Author,
    counter: Counter,
    router: Router,
  ): Op[] {
    if (content !== "text") unbuilt(content);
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
