/** {@link Held} {@link Parted} */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";
import type { Parted, Valued as Held } from "../../../../../docs/spec/fields/log.yaml";

export interface Entry {
  readonly id: number;
  refs: number;
  readonly value: Value;
}

export class Values {
  constructor(
    readonly number: Inc,
    public entries: Entry[] = [],
  ) {}

  get last(): number {
    return this.entries[this.entries.length - 1]?.id ?? 0;
  }

  get(id: number): Value | undefined {
    const entry = this.entries[this.place(id)];
    return entry?.id === id ? entry.value : undefined;
  }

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
