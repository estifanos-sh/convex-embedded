import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Run } from "../../sequence/v2/run";
import { Codec } from "../../sequence/v2/codec";
import type { Ids } from "../../../../../docs/spec/storage/component/versions.md";

/** A writer's consecutive clocks `[clock, clock + len)`, the writer by its hex. */
export interface Segment {
  readonly writer: string;
  readonly clock: number;
  readonly len: number;
}

/** A segment's piece as an `ids` row files it: its level, and its bucket at that level. */
export interface Piece extends Segment {
  readonly level: number;
  readonly bucket: number;
}

/** A piece as its bucket's row holds it: its clocks and the page position (encoded) holding it. */
export interface Filed {
  readonly clock: number;
  readonly len: number;
  readonly position: Uint8Array;
}

/**
 * The id index's segments ({@link Ids}): the clocks of each writer an order leaf
 * page holds, coalesced across its runs, and how a segment is filed. A segment's level is set by
 * its length, `64^level ≤ len < 64^(level+1)` (the last level taking every longer one), and it is
 * cut at its level's buckets, `64^(level+1)` clocks wide, so a segment is at most two pieces below
 * the last level, and a bucket holds at most 64 pieces a version and two at its edges: a bucket's
 * row, its pieces and the pages holding them, stays well within a document.
 */
export class Segments {
  static readonly LEVELS = 3;

  static width(this: void, level: number): number {
    return 64 ** (level + 1);
  }

  static level(this: void, len: number): number {
    let level = 0;
    while (level + 1 < Segments.LEVELS && len >= Segments.width(level)) level += 1;
    return level;
  }

  static bucket(this: void, level: number, clock: number): number {
    return Math.floor(clock / Segments.width(level));
  }

  /** The segments `runs` hold, by writer and clock. */
  static of(this: void, runs: readonly Run[]): Segment[] {
    const spans = runs
      .map((run) => ({ writer: run.first.writer.hex, clock: run.first.clock, len: run.len }))
      .sort((a, b) => (a.writer === b.writer ? a.clock - b.clock : a.writer < b.writer ? -1 : 1));
    return Segments.#join(spans);
  }

  /** Sorted spans, overlapping or touching ones of a writer joined. */
  static #join(this: void, spans: readonly Segment[]): Segment[] {
    const out: Segment[] = [];
    for (const span of spans) {
      const last = out.at(-1);
      if (
        last !== undefined &&
        last.writer === span.writer &&
        span.clock <= last.clock + last.len
      ) {
        const end = Math.max(last.clock + last.len, span.clock + span.len);
        out[out.length - 1] = { writer: last.writer, clock: last.clock, len: end - last.clock };
      } else out.push(span);
    }
    return out;
  }

  static #sort(this: void, spans: readonly Segment[]): Segment[] {
    return [...spans].sort((a, b) =>
      a.writer === b.writer ? a.clock - b.clock : a.writer < b.writer ? -1 : 1,
    );
  }

  /** The union of segment lists. */
  static union(this: void, ...lists: readonly (readonly Segment[])[]): Segment[] {
    return Segments.#join(Segments.#sort(lists.flat()));
  }

  /** `a` less `b`. */
  static minus(this: void, a: readonly Segment[], b: readonly Segment[]): Segment[] {
    const taken = new Map<string, Segment[]>();
    for (const span of Segments.union(b)) {
      const held = taken.get(span.writer) ?? [];
      held.push(span);
      taken.set(span.writer, held);
    }
    const out: Segment[] = [];
    for (const span of Segments.union(a)) {
      let clock = span.clock;
      const end = span.clock + span.len;
      for (const cut of taken.get(span.writer) ?? []) {
        const low = cut.clock;
        const high = cut.clock + cut.len;
        if (high <= clock || low >= end) continue;
        if (low > clock) out.push({ writer: span.writer, clock, len: low - clock });
        clock = Math.max(clock, high);
      }
      if (clock < end) out.push({ writer: span.writer, clock, len: end - clock });
    }
    return out;
  }

  /** `a` within `b`. */
  static within(this: void, a: readonly Segment[], b: readonly Segment[]): Segment[] {
    return Segments.minus(a, Segments.minus(a, b));
  }

  /** The rows that file `segment`: its pieces at its level, one a bucket it crosses. */
  static pieces(this: void, segment: Segment): Piece[] {
    const level = Segments.level(segment.len);
    const width = Segments.width(level);
    const out: Piece[] = [];
    let clock = segment.clock;
    const end = segment.clock + segment.len;
    while (clock < end) {
      const bucket = Segments.bucket(level, clock);
      const next = Math.min(end, (bucket + 1) * width);
      out.push({ writer: segment.writer, clock, len: next - clock, level, bucket });
      clock = next;
    }
    return out;
  }

  /** `count (u64(clock) u64(len) lp(position))*`. */
  static encode(this: void, pieces: readonly Filed[]): Uint8Array {
    return Bytes.encode((out) => {
      out.count(pieces.length);
      for (const piece of pieces) {
        out.count(piece.clock);
        out.count(piece.len);
        out.bytes(piece.position);
      }
    });
  }

  static decode(this: void, bytes: Uint8Array): Filed[] {
    const reader = new Reader(bytes);
    const count = reader.count();
    const out: Filed[] = [];
    for (let at = 0; at < count; at++) {
      const clock = Codec.number(reader, "a piece's clock");
      const len = Codec.number(reader, "a piece's length");
      out.push({ clock, len, position: reader.bytes().slice() });
    }
    reader.finish();
    return out;
  }
}
