/** `crates/sequence/src/fold/keyed.rs` is the same; its `Map` is `Mapping`, its `Set` `Members`. */ import type { Value } from "convex/values";

import { Key } from "../key";
import { Values } from "../values";
import type { Rows, Seen } from "./rows";
import type { Exact, Keyed } from "../../../../../docs/spec/fields/conflicts.yaml";

export interface Entry {
  readonly row: number;
  readonly index: number;
  readonly value: Value | undefined;
}

/** {@link Keyed} */
export class Register {
  entries: Entry[] = [];

  push(row: number, index: number, value: Value | undefined): void {
    this.entries.push({ row, index, value });
  }

  drop(row: number, index: number): void {
    this.entries = this.entries.filter((entry) => entry.row !== row || entry.index !== index);
  }

  get empty(): boolean {
    return this.entries.length === 0;
  }

  best(rows: Rows, seen: Seen): Entry | undefined {
    let best: Entry | undefined;
    for (const entry of this.entries) {
      if (!seen.knows(rows, entry.row)) continue;
      if (best === undefined || rows.order(entry.row, entry.index, best.row, best.index) > 0)
        best = entry;
    }
    return best;
  }

  value(rows: Rows, seen: Seen): Value | undefined {
    return this.best(rows, seen)?.value;
  }
}

export class Mapping {
  readonly keys = new Map<string, Register>();

  register(key: string): Register {
    const held = this.keys.get(key);
    if (held !== undefined) return held;
    const made = new Register();
    this.keys.set(key, made);
    return made;
  }

  drop(key: string, row: number, index: number): void {
    const register = this.keys.get(key);
    if (register === undefined) return;
    register.drop(row, index);
    if (register.empty) this.keys.delete(key);
  }

  get sorted(): readonly (readonly [string, Register])[] {
    return [...this.keys].sort(([a], [b]) => Values.compare(a, b));
  }

  plain(rows: Rows, seen: Seen, out: { [key: string]: Value }): void {
    for (const [key, register] of this.keys) {
      const value = register.value(rows, seen);
      if (value !== undefined) out[key] = value;
    }
  }
}

export class Members {
  readonly keys = new Map<string, Register>();

  member(value: Value): Register {
    const key = Key.text(value);
    const held = this.keys.get(key);
    if (held !== undefined) return held;
    const made = new Register();
    this.keys.set(key, made);
    return made;
  }

  drop(value: Value, row: number, index: number): void {
    const key = Key.text(value);
    const register = this.keys.get(key);
    if (register === undefined) return;
    register.drop(row, index);
    if (register.empty) this.keys.delete(key);
  }

  /** The members' keys in their byte order: lowercase hex sorts as its bytes do. */
  get sorted(): readonly (readonly [string, Register])[] {
    return [...this.keys].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  }

  members(rows: Rows, seen: Seen): Value[] {
    const out: Value[] = [];
    for (const [, register] of this.sorted) {
      const value = register.value(rows, seen);
      if (value !== undefined) out.push(value);
    }
    return out;
  }
}

/** {@link Exact} */
export class Count {
  entries: (readonly [number, number, number])[] = [];

  value(rows: Rows, seen: Seen): number {
    let sum = 0n;
    for (const [row, , diff] of this.entries) if (seen.knows(rows, row)) sum += BigInt(diff);
    return Number(sum);
  }
}
