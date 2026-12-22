import { Register } from "./keyed";
import { Registers } from "./registers";
import { compare } from "../../lib/compare";
import type { Value } from "convex/values";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { keyText } from "../key";
import { type Rows } from "./rows";
import { type Seen } from "./seen";
import type { Work } from "./work";

export class Members extends Registers {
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

  member(value: Value): Register {
    return this.register(keyText(value));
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
