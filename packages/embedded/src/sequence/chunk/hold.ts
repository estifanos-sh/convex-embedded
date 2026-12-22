import { EmbeddedInvariantError } from "../../lib/error";
import type { Inc } from "./key";
import type { Order } from "./order";
import type { Cost, Explicit } from "../../../../../docs/spec/principles.yaml";

/** {@link Explicit} {@link Cost} */
export class Hold<V, O extends Order = Inc[]> {
  readonly held = new Map<Inc, V>();
  readonly seen = new Map<Inc, V>();

  constructor(public order: O) {}

  holds(number: Inc): boolean {
    return this.held.has(number);
  }

  get(number: Inc): V | undefined {
    return this.held.get(number);
  }

  insert(number: Inc, value: V): void {
    this.held.set(number, value);
  }

  remove(number: Inc): void {
    this.held.delete(number);
  }

  known(number: Inc): V | undefined {
    return this.held.get(number) ?? this.seen.get(number);
  }

  /** {@link Cost} */
  peek(number: Inc, read: () => V): V {
    const known = this.known(number);
    if (known !== undefined) return known;
    const value = read();
    this.seen.set(number, value);
    return value;
  }

  /** {@link Cost} */
  take(number: Inc, read: () => V): V {
    const held = this.held.get(number);
    if (held !== undefined) return held;
    let value = this.seen.get(number);
    if (value === undefined) value = read();
    else this.seen.delete(number);
    this.held.set(number, value);
    this.order.push(number);
    return value;
  }

  /** {@link Explicit} */
  unwind(this: Hold<V>, from: number): void {
    for (const number of this.order.splice(from)) {
      const held = this.held.get(number);
      if (held === undefined) throw new EmbeddedInvariantError("sequence: a chunk the fold read");
      this.seen.set(number, held);
      this.held.delete(number);
    }
  }
}
