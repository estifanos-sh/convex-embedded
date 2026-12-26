import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Inc } from "./key";
import { Values } from "./values";
import { point } from "../point";

export interface Shelf {
  readonly number: Inc;
  readonly first: number;
  readonly version: number;
}

const unvalued = (): never => {
  throw new EmbeddedInvariantError("sequence: a mark's value the field's values hold");
};

export interface Applied {
  readonly written: Values[];
  readonly dropped: Inc[];
}

export class Valued {
  constructor(
    public given = 0,
    readonly shelves: Shelf[] = [],
  ) {}

  static empty(this: void, number: Inc): Valued {
    return new Valued(0, [{ number, first: 1, version: 0 }]);
  }

  find(id: number): Inc | undefined {
    const lo = point(this.shelves, (shelf) => shelf.first <= id);
    return this.shelves[Math.max(lo - 1, 0)]?.number;
  }

  clone(): Valued {
    return new Valued(this.given, [...this.shelves]);
  }

  write(out: Bytes): void {
    out.u32(this.given);
    out.count(this.shelves.length);
    for (const shelf of this.shelves) {
      out.u32(shelf.number);
      out.u32(shelf.first);
      out.u32(shelf.version);
    }
  }

  static read(this: void, reader: Reader): Valued {
    const given = reader.u32();
    const n = reader.count();
    const shelves: Shelf[] = [];
    for (let at = 0; at < n; at++)
      shelves.push({ number: reader.u32(), first: reader.u32(), version: reader.u32() });
    return new Valued(given, shelves);
  }

  static lookup(this: void, values: readonly Values[], id: number): Value {
    const lo = point(values, ({ entries }) => {
      const last = entries[entries.length - 1];
      return last === undefined || last.id < id;
    });
    const value = values[lo]?.get(id);
    return value === undefined ? unvalued() : value;
  }
}
