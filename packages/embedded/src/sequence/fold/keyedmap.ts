import { Register, reachedRegisters } from "./keyed";
import type { Value } from "convex/values";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { compareStrings } from "../values";
import { type Rows } from "./rows";
import { type Seen } from "./seen";
import type { Work } from "./work";
import type { Seed } from "../../../../../docs/spec/fields/merge.yaml";

export class KeyedMap {
  readonly keys = new Map<string, Register>();
  collapsed = false;

  /** {@link Seed} */
  encode(out: Bytes, declared: (key: string) => boolean): void {
    const kept = this.sorted.filter(
      ([key, register]) => register.winner !== undefined || declared(key),
    );
    out.bool(kept.length === 0 && (this.collapsed || this.keys.size > 0));
    out.count(kept.length);
    for (const [key, register] of kept) {
      out.str(key);
      register.encode(out);
    }
  }

  static decode(reader: Reader): KeyedMap {
    const out = new KeyedMap();
    out.collapsed = reader.bool();
    for (let at = reader.count(); at > 0; at--) {
      const key = reader.str();
      out.keys.set(key, Register.decode(reader));
    }
    return out;
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    return this.collapsed || reachedRegisters(this.keys.values(), rows, seen, work);
  }

  register(key: string): Register {
    const held = this.keys.get(key);
    if (held !== undefined) return held;
    const made = new Register();
    this.keys.set(key, made);
    return made;
  }

  drop(rows: Rows, key: string, row: number, index: number): void {
    const register = this.keys.get(key);
    if (register === undefined) return;
    register.drop(rows, row, index);
    if (register.empty) this.keys.delete(key);
  }

  get sorted(): readonly (readonly [string, Register])[] {
    return [...this.keys].sort(([a], [b]) => compareStrings(a, b));
  }

  plain(rows: Rows, seen: Seen, work: Work, out: { [key: string]: Value }): void {
    for (const [key, register] of this.keys) {
      const value = register.value(rows, seen, work);
      if (value !== undefined) out[key] = value;
    }
  }
}
