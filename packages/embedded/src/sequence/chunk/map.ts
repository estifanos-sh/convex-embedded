/**
 * K4's re-key maps (keys.md, k4fix.md): when a fold writes a chunk again as one or two runs of
 * new incarnations, its old segments are kept as a map, for good, and a key of the replaced
 * incarnation is translated through it. A char the map holds becomes its new offset; any other
 * key becomes `new key of the last mapped char before it ‖ escape ‖ the old key`, so stale keys
 * keep their order under the char they followed, and a stale delete of dead text names nothing.
 * `crates/sequence/src/chunk/map.rs` is the same (`Map`, `Maps`).
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { Spelling } from "./codec";
import { type El, Element, type Inc, Key, type Run, Runs } from "./key";
import { Seg, type Span } from "./text";

/** One span of the old incarnation's chars, and where its first char went. */
export interface Moved {
  readonly run: Run;
  readonly off: number;
  readonly len: number;
  readonly inc: Inc;
  readonly to: number;
}

/** A count of a span's chars that sort before `key`, the two of one incarnation. */
const below = (run: Run, off: number, len: number, key: Key): number => {
  if (!Runs.within(key, run)) return Key.char(run, off).raw(key) < 0 ? len : 0;
  const at = key.at(run.length);
  if (at?.kind !== "off") return 0;
  const most = key.length > run.length + 1 ? at.off : at.off - 1;
  return Math.min(Math.max(most - off + 1, 0), len);
};

export class KeyMap {
  /** `inc` is the incarnation it replaced; `at` the version it was made at, so a key a view holds
   * at a version past it is already new. */
  constructor(
    readonly inc: Inc,
    readonly at: number,
    readonly entries: readonly Moved[],
  ) {}

  /** {@link KeyMap.moved} of the one char at `off` of `run`, a key of the incarnation it
   * replaced: the run it goes to and its offset there. */
  step(run: Run, off: number): [Run, number] | undefined {
    const [piece] = this.moved({ run, off, len: 1 });
    return piece === undefined ? undefined : [piece.run, piece.off];
  }

  /** One span of the old incarnation in the keys of the incarnations that replaced it. An
   * unmapped stretch ends at the next entry of any run (k4fix.md, fix 1). */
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
      if (at !== undefined && Runs.equal(at.run, span.run) && o < at.off + at.len) {
        const n = Math.min(end, at.off + at.len) - o;
        out.push({ run: [Element.inc(at.inc)], off: at.to + o - at.off, len: n });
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
      const run: El[] = [Element.inc(inc), Element.off(under), { kind: "escape", inc: this.inc }];
      run.push(...span.run.slice(1));
      out.push({ run, off: o, len: n });
      o += n;
    }
    return out;
  }

  /** The map's bytes: the incarnation replaced, its version, then each entry as a chunk spells a
   * segment, with the incarnation it went to and its first new offset. */
  write(out: Bytes): void {
    out.u32(this.inc);
    out.u32(this.at);
    Spelling.segments(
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
    const segs = Spelling.readSegments(reader, inc);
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

/** The maps a translation reads, each by the incarnation it replaced. */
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

  /** {@link KeyMaps.current} of the one char at `off` of `run`: the run it stands in through
   * each map that retired its incarnation, and its offset there. */
  standing(run: Run, off: number): [Run, number] | undefined {
    let now: [Run, number] | undefined = [run, off];
    for (;;) {
      const first: El | undefined = now?.[0][0];
      const map: KeyMap | undefined = first?.kind === "inc" ? this.#maps.get(first.inc) : undefined;
      if (now === undefined || map === undefined) return now;
      now = map.step(now[0], now[1]);
    }
  }

  /** Every span of `span` in the keys of the incarnations that stand at version `upto`, naming in
   * `read` each map it went through. */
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
