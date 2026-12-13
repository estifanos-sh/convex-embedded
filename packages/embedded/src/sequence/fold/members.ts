import { Register, reachedRegisters } from "./keyed";
import { compare } from "../../lib/compare";
import type { Value } from "convex/values";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { keyText } from "../key";
import { type Rows } from "./rows";
import { type Seen } from "./seen";
import type { Work } from "./work";

export class Members {
  readonly keys = new Map<string, Register>();
  collapsed = false;

  encode(out: Bytes): void {
    const members = this.sorted.flatMap(([, register]) => {
      const value = register.winner;
      return value === undefined ? [] : [value];
    });
    out.bool(members.length === 0 && (this.collapsed || this.keys.size > 0));
    out.count(members.length);
    for (const value of members) out.value(value);
  }

  static decode(reader: Reader): Members {
    const out = new Members();
    out.collapsed = reader.bool();
    for (let at = reader.count(); at > 0; at--) {
      const value = reader.value();
      out.keys.set(keyText(value), Register.seeded(value));
    }
    return out;
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    return this.collapsed || reachedRegisters(this.keys.values(), rows, seen, work);
  }

  member(value: Value): Register {
    const key = keyText(value);
    const held = this.keys.get(key);
    if (held !== undefined) return held;
    const made = new Register();
    this.keys.set(key, made);
    return made;
  }

  drop(rows: Rows, value: Value, row: number, index: number): void {
    const key = keyText(value);
    const register = this.keys.get(key);
    if (register === undefined) return;
    register.drop(rows, row, index);
    if (register.empty) this.keys.delete(key);
  }

  get sorted(): readonly (readonly [string, Register])[] {
    return [...this.keys].sort(([a], [b]) => compare(a, b));
  }

  members(rows: Rows, seen: Seen, work: Work): Value[] {
    const out: Value[] = [];
    for (const [, register] of this.sorted) {
      const value = register.value(rows, seen, work);
      if (value !== undefined) out.push(value);
    }
    return out;
  }
}
