/**
 * A text's live chars as segments in key order: a segment is a run, the offset of its first char
 * and the chars at consecutive offsets after it. There are no tombstones: an insert of a key
 * already held and a delete of a key not held are no work (hybrid.md). Lengths count scalars.
 * `crates/sequence/src/chunk/text.rs` is the same.
 */
import { Key, type Run, Runs } from "./key";
import type { Router } from "./router";

/** `len` chars of a run from `off`, named and not held: a delete's or a mark's target, an
 * insert's place. */
export interface Span {
  readonly run: Run;
  readonly off: number;
  readonly len: number;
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

  /** The code unit at which scalar `at` of `text` starts. */
  static unit(this: void, text: string, at: number): number {
    let index = 0;
    for (let n = 0; n < at && index < text.length; n++) {
      const unit = text.charCodeAt(index);
      index += unit >= 0xd800 && unit <= 0xdbff && index + 1 < text.length ? 2 : 1;
    }
    return index;
  }

  /** Two strings in the order of their UTF-8 bytes, which is their scalars' order. */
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

  /** Its chars from scalar `from` to `to`, as their own segment. */
  part(from: number, to: number): Seg {
    const a = Scalars.unit(this.text, from);
    const b = Scalars.unit(this.text, to);
    return new Seg(this.run, this.off + from, to - from, this.text.slice(a, b));
  }

  /** How many of its chars sort before `key`. */
  below(router: Router, key: Key): number {
    if (!Runs.within(key, this.run)) return router.cmp(this.key, key) < 0 ? this.len : 0;
    const at = key.at(this.run.length);
    if (at?.kind !== "off") return 0;
    const most = key.length > this.run.length + 1 ? at.off : at.off - 1;
    return Math.min(Math.max(most - this.off + 1, 0), this.len);
  }
}

export class Text {
  constructor(public segs: Seg[] = []) {}

  get chars(): number {
    let n = 0;
    for (const seg of this.segs) n += seg.len;
    return n;
  }

  render(): string {
    let out = "";
    for (const seg of this.segs) out += seg.text;
    return out;
  }

  clone(): Text {
    return new Text(this.segs.map((seg) => new Seg(seg.run, seg.off, seg.len, seg.text)));
  }

  /** The first segment that starts after `key`. */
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

  /** Places an insert at its key, joining a segment of its run it continues; a key held already
   * is left as it is. Answers the chars placed. */
  place(router: Router, ins: Seg): number {
    const n = ins.len;
    const at = this.upper(router, ins.key);
    const prev = this.segs[at - 1];
    if (prev !== undefined) {
      const same = Runs.equal(prev.run, ins.run);
      if (same && ins.off >= prev.off && ins.off < prev.end) return 0;
      if (same && prev.end === ins.off) {
        prev.text += ins.text;
        prev.len += n;
        return n;
      }
      const cut = prev.below(router, ins.key);
      if (cut < prev.len) {
        const rest = prev.part(cut, prev.len);
        this.segs[at - 1] = prev.part(0, cut);
        this.segs.splice(at, 0, ins, rest);
        return n;
      }
    }
    const next = this.segs[at];
    if (next !== undefined && Runs.equal(next.run, ins.run) && ins.off + n === next.off) {
      next.off = ins.off;
      next.text = ins.text + next.text;
      next.len += n;
      return n;
    }
    this.segs.splice(at, 0, ins);
    return n;
  }

  /** Drops the chars of a span it holds; a key it does not hold is no work. Answers the chars
   * dropped. */
  strike(router: Router, span: Span): number {
    let struck = 0;
    let pos = span.off;
    const end = span.off + span.len;
    while (pos < end) {
      const index = this.upper(router, Key.char(span.run, pos)) - 1;
      const seg = this.segs[index];
      if (seg === undefined || !Runs.equal(seg.run, span.run) || pos < seg.off || pos >= seg.end) {
        pos += 1;
        continue;
      }
      const from = pos - seg.off;
      const n = Math.min(seg.len - from, end - pos);
      const parts: Seg[] = [];
      if (from > 0) parts.push(seg.part(0, from));
      if (from + n < seg.len) parts.push(seg.part(from + n, seg.len));
      this.segs.splice(index, 1, ...parts);
      struck += n;
      pos += n;
    }
    return struck;
  }

  /** The char at visible position `index`, as a span of one. */
  at(index: number): Span | undefined {
    let rest = index;
    for (const seg of this.segs) {
      if (rest < seg.len) return { run: seg.run, off: seg.off + rest, len: 1 };
      rest -= seg.len;
    }
    return undefined;
  }

  /** The chars at visible positions `from` to `to`, a span for each segment they cross. */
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

  /** How many chars sort before `key`. */
  position(router: Router, key: Key): number {
    let n = 0;
    for (const seg of this.segs) n += seg.below(router, key);
    return n;
  }
}
