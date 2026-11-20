import { Values } from "../values";
import { Register } from "./keyed";

/** A scalar's marks by key, in key order: its few keys in one sorted array, not a map apiece. */
export class Keys {
  #held: (readonly [string, Register])[] = [];

  #at(key: string): readonly [number, boolean] {
    let [low, high] = [0, this.#held.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const held = this.#held[middle];
      if (held !== undefined && Values.compare(held[0], key) < 0) low = middle + 1;
      else high = middle;
    }
    return [low, this.#held[low]?.[0] === key];
  }

  get(key: string): Register | undefined {
    const [at, found] = this.#at(key);
    return found ? this.#held[at]?.[1] : undefined;
  }

  slot(key: string): Register {
    const [at, found] = this.#at(key);
    const held = found ? this.#held[at]?.[1] : undefined;
    if (held !== undefined) return held;
    const register = new Register();
    if (this.#held.length === 0) this.#held = [[key, register]];
    else this.#held.splice(at, 0, [key, register]);
    return register;
  }

  set(key: string, register: Register): void {
    const [at, found] = this.#at(key);
    if (found) this.#held[at] = [key, register];
    else if (this.#held.length === 0) this.#held = [[key, register]];
    else this.#held.splice(at, 0, [key, register]);
  }

  delete(key: string): void {
    const [at, found] = this.#at(key);
    if (found) this.#held.splice(at, 1);
  }

  retain(keep: (register: Register) => boolean): void {
    let kept = 0;
    for (const held of this.#held) if (keep(held[1])) this.#held[kept++] = held;
    this.#held.length = kept;
  }

  get empty(): boolean {
    return this.#held.length === 0;
  }

  [Symbol.iterator](): IterableIterator<readonly [string, Register]> {
    return this.#held[Symbol.iterator]();
  }
}
