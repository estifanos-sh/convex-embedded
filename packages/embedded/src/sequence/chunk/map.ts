import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Glossary } from "./codec";
import {
  type El,
  type Inc,
  Key,
  type Run,
  incElement,
  offElement,
  sameRun,
  withinRun,
} from "./key";
import { type Span } from "./text";
import { Seg } from "./seg";

export interface Moved {
  readonly run: Run;
  readonly off: number;
  readonly len: number;
  readonly inc: Inc;
  readonly to: number;
}

const below = (run: Run, off: number, len: number, key: Key): number => {
  if (!withinRun(key, run)) return Key.char(run, off).raw(key) < 0 ? len : 0;
  const at = key.at(run.length);
  if (at?.kind !== "off") return 0;
  const most = key.length > run.length + 1 ? at.off : at.off - 1;
  return Math.min(Math.max(most - off + 1, 0), len);
};

export class KeyMap {
  constructor(
    readonly inc: Inc,
    readonly at: number,
    readonly entries: readonly Moved[],
  ) {}

  step(run: Run, off: number): [Run, number] | undefined {
    const [piece] = this.moved({ run, off, len: 1 });
    return piece === undefined ? undefined : [piece.run, piece.off];
  }

  moved(span: Span): Span[] {
    const out: Span[] = [];
    let o = span.off;
    const end = span.off + span.len;
    const first = this.entries[0];
    if (first === undefined)
      throw new EmbeddedInvariantError("sequence: a re-key map with no entry");
    while (o < end) {
      const key = Key.char(span.run, o);
      let [lo, hi] = [0, this.entries.length];
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        const entry = this.entries[mid];
        if (entry === undefined) break;
        if (Key.char(entry.run, entry.off).raw(key) > 0) hi = mid;
        else lo = mid + 1;
      }
      const at = this.entries[lo - 1];
      if (at !== undefined && sameRun(at.run, span.run) && o < at.off + at.len) {
        const n = Math.min(end, at.off + at.len) - o;
        out.push({ run: [incElement(at.inc)], off: at.to + o - at.off, len: n });
        o += n;
        continue;
      }
      const next = this.entries[lo];
      const n =
        next === undefined
          ? end - o
          : Math.max(below(span.run, o, end - o, Key.char(next.run, next.off)), 1);
      const [inc, under] =
        at === undefined
          ? [first.inc, -1]
          : [at.inc, at.to + below(at.run, at.off, at.len, key) - 1];
      const run: El[] = [incElement(inc), offElement(under), { kind: "escape", inc: this.inc }];
      run.push(...span.run.slice(1));
      out.push({ run, off: o, len: n });
      o += n;
    }
    return out;
  }

  write(out: Bytes): void {
    out.u32(this.inc);
    out.u32(this.at);
    Glossary.segments(
      out,
      this.entries.map((entry) => new Seg(entry.run, entry.off, entry.len, "")),
    );
    for (const entry of this.entries) {
      out.u32(entry.inc);
      out.i64(entry.to);
    }
  }

  static read(this: void, reader: Reader): KeyMap {
    const inc = reader.u32();
    const at = reader.u32();
    const segs = Glossary.readSegments(reader, inc);
    const entries: Moved[] = segs.map((seg) => ({
      run: seg.run,
      off: seg.off,
      len: seg.len,
      inc: reader.u32(),
      to: reader.i64(),
    }));
    return new KeyMap(inc, at, entries);
  }
}

export class KeyMaps {
  readonly #maps = new Map<Inc, KeyMap>();

  insert(map: KeyMap): void {
    this.#maps.set(map.inc, map);
  }

  clone(): KeyMaps {
    const out = new KeyMaps();
    for (const map of this.#maps.values()) out.insert(map);
    return out;
  }

  standing(run: Run, off: number): [Run, number] | undefined {
    let now: [Run, number] | undefined = [run, off];
    for (;;) {
      const first: El | undefined = now?.[0][0];
      const map: KeyMap | undefined = first?.kind === "inc" ? this.#maps.get(first.inc) : undefined;
      if (now === undefined || map === undefined) return now;
      now = map.step(now[0], now[1]);
    }
  }

  current(span: Span, upto: number, read: Set<Inc>): Span[] {
    const first = span.run[0];
    if (first?.kind !== "inc") return [span];
    const map = this.#maps.get(first.inc);
    if (map === undefined || map.at >= upto) return [span];
    read.add(first.inc);
    const out: Span[] = [];
    for (const each of map.moved(span)) out.push(...this.current(each, upto, read));
    return out;
  }
}
