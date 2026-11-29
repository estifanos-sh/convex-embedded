/**
 * A rich text's mark values, held once a field ({@link Held}): a mark op's value takes the id of
 * an equal value of its key the chars it paints touch or cover, or else is given an id when it is
 * folded, past every id the field gave, and entered in the last value chunk; a chunk's
 * mark section names the id, never the value, so a chunk's bytes are its chars and keys whatever
 * its marks hold. Each value stands in an entry of a value chunk with the number of stored chunks
 * that name it, value chunks in id order beside the router (`Valued`, `valued.ts`), each found by the
 * least id it may hold, so a fold reads only the value chunks of the ids it touched. A container
 * is born with one value chunk, and its last is never dropped.
 *
 * ```text
 * values = uv(n) (uv(id − previous id) uv(refs) value)*          -- in id order
 * valued = uv(given) uv(n) (u32(chunk) u32(first) u32(version))*  -- the control's, a rich text's
 * ```
 *
 * A fold's finish counts, for each id, the chunks naming it that it wrote less those it read
 * (`Counts`, `counts.ts`), and `Valued.apply` adds the counts to the entries: an entry whose count
 * falls to none, a value the fold gave that no chunk it wrote names among them, leaves, and a
 * value chunk left empty leaves the directory and the store, so dropping a value costs the chunks
 * that stopped naming it. A value chunk past the bound splits in halves by id, a value past it alone in its
 * chunk, which Parted cuts as it cuts every document ({@link Parted}).
 * `crates/sequence/src/chunk/values.rs` is the same.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";
import type { Parted, Valued as Held } from "../../../../../docs/spec/fields/log.yaml";

/** One value: its id, the chunks that name it, and the value. */
export interface Entry {
  readonly id: number;
  refs: number;
  readonly value: Value;
}

/** A value chunk: its entries in id order. */
export class Values {
  constructor(
    readonly number: Inc,
    public entries: Entry[] = [],
  ) {}

  /** The id it names last, none when it holds none. */
  get last(): number {
    return this.entries[this.entries.length - 1]?.id ?? 0;
  }

  /** The value `id` names, if this chunk holds it. */
  get(id: number): Value | undefined {
    const entry = this.entries[this.place(id)];
    return entry?.id === id ? entry.value : undefined;
  }

  /** The place of the first entry at or past `id`. */
  place(id: number): number {
    let [lo, hi] = [0, this.entries.length];
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if ((this.entries[mid]?.id ?? 0) < id) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  write(out: Bytes): void {
    out.count(this.entries.length);
    let last = 0;
    for (const entry of this.entries) {
      out.u32(entry.id - last);
      out.u32(entry.refs);
      out.value(entry.value);
      last = entry.id;
    }
  }

  encode(): Uint8Array {
    const out = new Bytes();
    this.write(out);
    return out.finish();
  }

  static read(this: void, reader: Reader, number: Inc): Values {
    const n = reader.count();
    const entries: Entry[] = [];
    let last = 0;
    for (let at = 0; at < n; at++) {
      const gap = reader.u32();
      if (gap === 0) reader.refuse("value ids in order from 1");
      const id = last + gap;
      const refs = reader.u32();
      entries.push({ id, refs, value: reader.value() });
      last = id;
    }
    return new Values(number, entries);
  }

  static decode(this: void, bytes: Uint8Array, number: Inc): Values {
    const reader = new Reader(bytes);
    const values = Values.read(reader, number);
    reader.finish();
    return values;
  }
}
