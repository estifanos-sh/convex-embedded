import { compare } from "../../lib/compare";
import { Writer } from "../writer";
import type { Floor, Frontier as FrontierLaw } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link FrontierLaw} */
export class Frontier {
  readonly #known: [Writer, number][] = [];

  constructor(known: readonly (readonly [Writer, number])[] = []) {
    const sorted = [...known].sort(([a], [b]) => compare(a.hex, b.hex));
    for (const [writer, counter] of sorted) {
      const last = this.#known.at(-1);
      if (last !== undefined && last[0].hex === writer.hex) last[1] = Math.max(last[1], counter);
      else this.#known.push([writer, counter]);
    }
    for (let at = this.#known.length - 1; at >= 0; at--)
      if (this.#known[at]?.[1] === 0) this.#known.splice(at, 1);
  }

  #find(writer: Writer): number {
    let [low, high] = [0, this.#known.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const held = this.#known[middle]?.[0].hex ?? "";
      if (held < writer.hex) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  get(writer: Writer): number {
    const held = this.#known[this.#find(writer)];
    return held !== undefined && held[0].hex === writer.hex ? held[1] : 0;
  }

  get entries(): readonly (readonly [Writer, number])[] {
    return this.#known;
  }

  equals(other: Frontier): boolean {
    return (
      this.#known.length === other.#known.length &&
      this.#known.every(
        ([writer, counter], at) =>
          other.#known[at]?.[0].hex === writer.hex && other.#known[at]?.[1] === counter,
      )
    );
  }

  /** {@link Floor} */
  static meet(frontiers: readonly Frontier[]): Frontier {
    const [first, ...rest] = frontiers;
    if (first === undefined) return new Frontier();
    return new Frontier(
      first.entries.map(
        ([writer, counter]) =>
          [
            writer,
            rest.reduce((low, frontier) => Math.min(low, frontier.get(writer)), counter),
          ] as const,
      ),
    );
  }

  raise(writer: Writer, counter: number): void {
    const at = this.#find(writer);
    const held = this.#known[at];
    if (held !== undefined && held[0].hex === writer.hex) held[1] = Math.max(held[1], counter);
    else if (counter > 0) this.#known.splice(at, 0, [writer, counter]);
  }
}
