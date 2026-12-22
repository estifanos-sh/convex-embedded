import { Register, reachedRegisters } from "./keyed";
import { type Rows } from "./rows";
import { type Seen } from "./seen";
import type { Work } from "./work";

export class Registers {
  readonly keys = new Map<string, Register>();
  collapsed = false;

  get empty(): boolean {
    return this.keys.size === 0 && !this.collapsed;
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
}
