import { Key, type Run, Runs } from "./key";
import type { Router } from "./router";
import type { Ahead } from "../../../../../docs/spec/sync/peers.yaml";

export interface Span {
  readonly run: Run;
  readonly off: number;
  readonly len: number;
}

export interface Piece {
  readonly index: number;
  readonly from: number;
  readonly len: number;
  readonly at: number;
}

export interface Held {
  readonly pieces: readonly Piece[];
  readonly walked: number;
}

export class Scalars {
  static count(this: void, text: string): number {
    let n = 0;
    for (let at = 0; at < text.length; at++) {
      const unit = text.charCodeAt(at);
      if (unit < 0xd800 || unit > 0xdbff) n += 1;
    }
    return n;
  }

  static unit(this: void, text: string, at: number): number {
    let index = 0;
    for (let n = 0; n < at && index < text.length; n++) {
      const unit = text.charCodeAt(index);
      index += unit >= 0xd800 && unit <= 0xdbff && index + 1 < text.length ? 2 : 1;
    }
    return index;
  }

  static compare(this: void, a: string, b: string): number {
    let x = 0;
    let y = 0;
    while (x < a.length && y < b.length) {
      const p = a.codePointAt(x) ?? 0;
      const q = b.codePointAt(y) ?? 0;
      if (p !== q) return p < q ? -1 : 1;
      x += p > 0xffff ? 2 : 1;
      y += q > 0xffff ? 2 : 1;
    }
    return (x < a.length ? 1 : 0) - (y < b.length ? 1 : 0);
  }
}

export class Seg {
  constructor(
    public run: Run,
    public off: number,
    public len: number,
    public text: string,
  ) {}

  static of(this: void, run: Run, off: number, text: string): Seg {
    return new Seg(run, off, Scalars.count(text), text);
  }

  get key(): Key {
    return Key.char(this.run, this.off);
  }

  get end(): number {
    return this.off + this.len;
  }

  part(from: number, to: number): Seg {
    const a = Scalars.unit(this.text, from);
    const b = Scalars.unit(this.text, to);
    return new Seg(this.run, this.off + from, to - from, this.text.slice(a, b));
  }

  below(router: Router, key: Key): number {
    if (!Runs.within(key, this.run)) return router.cmp(this.key, key) < 0 ? this.len : 0;
    const at = key.at(this.run.length);
    if (at?.kind !== "off") return 0;
    const most = key.length > this.run.length + 1 ? at.off : at.off - 1;
    return Math.min(Math.max(most - this.off + 1, 0), this.len);
  }
}

export class Text {
  #chars = 0;

  constructor(readonly segs: Seg[] = []) {
    for (const seg of segs) this.#chars += seg.len;
  }

  get chars(): number {
    return this.#chars;
  }

  render(): string {
    let out = "";
    for (const seg of this.segs) out += seg.text;
    return out;
  }

  clone(): Text {
    return new Text(this.segs.map((seg) => new Seg(seg.run, seg.off, seg.len, seg.text)));
  }

  upper(router: Router, key: Key): number {
    let [lo, hi] = [0, this.segs.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const seg = this.segs[mid];
      if (seg === undefined) break;
      if (router.cmp(seg.key, key) > 0) hi = mid;
      else lo = mid + 1;
    }
    return lo;
  }

  /** {@link Ahead} */
  cut(router: Router, ins: Seg): number {
    if (ins.len < 2) return ins.len;
    const next = this.segs[this.upper(router, ins.key)];
    if (next === undefined) return ins.len;
    const cut = ins.below(router, next.key);
    return cut === 0 ? ins.len : cut;
  }

  place(router: Router, ins: Seg): number | undefined {
    const n = ins.len;
    const at = this.upper(router, ins.key);
    const before = this.before(at);
    const prev = this.segs[at - 1];
    if (prev !== undefined) {
      const same = Runs.equal(prev.run, ins.run);
      const start = before - prev.len;
      if (same && ins.off >= prev.off && ins.off < prev.end) return undefined;
      if (same && prev.end === ins.off) {
        prev.text += ins.text;
        prev.len += n;
        this.#chars += n;
        return before;
      }
      const cut = prev.below(router, ins.key);
      if (cut < prev.len) {
        const rest = prev.part(cut, prev.len);
        this.segs[at - 1] = prev.part(0, cut);
        this.segs.splice(at, 0, ins, rest);
        this.#chars += n;
        return start + cut;
      }
    }
    const next = this.segs[at];
    if (next !== undefined && Runs.equal(next.run, ins.run) && ins.off + n === next.off) {
      next.off = ins.off;
      next.text = ins.text + next.text;
      next.len += n;
      this.#chars += n;
      return before;
    }
    this.segs.splice(at, 0, ins);
    this.#chars += n;
    return before;
  }

  before(index: number): number {
    let n = 0;
    if (2 * index <= this.segs.length) {
      for (let at = 0; at < index; at++) n += this.segs[at]?.len ?? 0;
      return n;
    }
    for (let at = index; at < this.segs.length; at++) n += this.segs[at]?.len ?? 0;
    return this.#chars - n;
  }

  strike(router: Router, span: Span): Held {
    const held = this.held(router, span);
    this.remove(held);
    return held;
  }

  remove(held: Held): void {
    const first = held.pieces[0];
    const last = held.pieces[held.pieces.length - 1];
    if (first === undefined || last === undefined) return;
    const kept: Seg[] = [];
    let next = 0;
    for (let index = first.index; index <= last.index; index++) {
      const seg = this.segs[index];
      if (seg === undefined) continue;
      const piece = held.pieces[next];
      if (piece?.index !== index) {
        kept.push(seg);
        continue;
      }
      next += 1;
      this.#chars -= piece.len;
      if (piece.from > 0) kept.push(seg.part(0, piece.from));
      if (piece.from + piece.len < seg.len) kept.push(seg.part(piece.from + piece.len, seg.len));
    }
    this.segs.splice(first.index, last.index - first.index + 1, ...kept);
  }

  gaps(span: Span, held: Held): (readonly [number, number])[] {
    const end = span.off + span.len;
    const gaps: (readonly [number, number])[] = [];
    let from = span.off;
    for (const piece of held.pieces) {
      const seg = this.segs[piece.index];
      if (seg === undefined) continue;
      const at = seg.off + piece.from;
      if (from < at) gaps.push([from, at]);
      from = at + piece.len;
    }
    if (from < end) gaps.push([from, end]);
    return gaps;
  }

  held(router: Router, span: Span): Held {
    const end = span.off + span.len;
    const stop = Key.char(span.run, end);
    let index = this.upper(router, Key.char(span.run, span.off));
    const prev = this.segs[index - 1];
    if (prev !== undefined && Runs.equal(prev.run, span.run) && span.off < prev.end) index -= 1;
    let at = this.before(index);
    const pieces: Piece[] = [];
    let walked = 0;
    for (let seg = this.segs[index]; seg !== undefined; seg = this.segs[++index]) {
      if (router.cmp(seg.key, stop) >= 0) break;
      walked += 1;
      if (Runs.equal(seg.run, span.run)) {
        const [lo, hi] = [Math.max(seg.off, span.off), Math.min(seg.end, end)];
        if (lo < hi)
          pieces.push({ index, from: lo - seg.off, len: hi - lo, at: at + lo - seg.off });
      }
      at += seg.len;
    }
    return { pieces, walked };
  }

  at(index: number): Span | undefined {
    let rest = index;
    for (const seg of this.segs) {
      if (rest < seg.len) return { run: seg.run, off: seg.off + rest, len: 1 };
      rest -= seg.len;
    }
    return undefined;
  }

  spans(from: number, to: number): Span[] {
    const out: Span[] = [];
    let start = 0;
    for (const seg of this.segs) {
      const end = start + seg.len;
      const [lo, hi] = [Math.max(from, start), Math.min(to, end)];
      if (lo < hi) out.push({ run: seg.run, off: seg.off + lo - start, len: hi - lo });
      if (end >= to) break;
      start = end;
    }
    return out;
  }

  position(router: Router, key: Key): number {
    let n = 0;
    for (const seg of this.segs) n += seg.below(router, key);
    return n;
  }
}
