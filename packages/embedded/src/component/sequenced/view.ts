import { compare } from "../../lib/compare";
import { Hex } from "../../lib/digest";
import { hostedError } from "../../lib/error";
import { WRITER } from "../../sequence/writer";
import { Writer } from "../../sequence/writer";
import { type Row } from "../../sequence/fold/row";
import { Frontier } from "../../sequence/fold/frontier";
import type { Filter } from "../../../../../docs/spec/fields/merge.yaml";

const ENTRY = WRITER + 6;

export type Held = readonly (readonly [string, number])[];

/** {@link Filter} */
export class View {
  readonly #highest = new Map<string, number>();

  constructor(held: Held | Frontier = []) {
    if (held instanceof Frontier)
      for (const [writer, counter] of held.entries) this.raise(writer.hex, counter);
    else for (const [writer, counter] of held) this.raise(writer, counter);
  }

  static authored(this: void, row: Row): View {
    const view = new View(row.frontier);
    view.raise(row.writer.hex, row.counter);
    return view;
  }

  get(writer: string): number {
    return this.#highest.get(writer) ?? 0;
  }

  raise(writer: string, counter: number): void {
    if (counter > this.get(writer)) this.#highest.set(writer, counter);
  }

  readonly knows = (writer: string, counter: number): boolean => this.get(writer) >= counter;

  get copy(): View {
    return new View(this.held);
  }

  get held(): Held {
    return [...this.#highest].sort(([a], [b]) => compare(a, b));
  }

  get frontier(): Frontier {
    return new Frontier(
      this.held.map(([hex, counter]) => {
        const bytes = Hex.decode(hex);
        if (bytes === undefined) throw hostedError("EMBEDDED_INVARIANT", "a frontier's writer");
        return [new Writer(bytes), counter] as const;
      }),
    );
  }

  get bytes(): ArrayBuffer {
    const held = this.held;
    const out = new Uint8Array(held.length * ENTRY);
    const counters = new DataView(out.buffer);
    held.forEach(([writer, counter], at) => {
      const bytes = Hex.decode(writer);
      if (bytes === undefined) throw hostedError("EMBEDDED_INVARIANT", "a frontier's writer");
      out.set(bytes, at * ENTRY);
      counters.setUint16(at * ENTRY + WRITER, Math.floor(counter / 2 ** 32));
      counters.setUint32(at * ENTRY + WRITER + 2, counter % 2 ** 32);
    });
    return out.buffer;
  }

  static decode(this: void, bytes: ArrayBuffer): View {
    const held = new Uint8Array(bytes);
    const counters = new DataView(bytes);
    const view = new View();
    for (let at = 0; at + ENTRY <= held.length; at += ENTRY)
      view.raise(
        Hex.encode(held.subarray(at, at + WRITER)),
        counters.getUint16(at + WRITER) * 2 ** 32 + counters.getUint32(at + WRITER + 2),
      );
    return view;
  }

  union(other: View): View {
    const out = this.copy;
    for (const [writer, counter] of other.held) out.raise(writer, counter);
    return out;
  }

  past(other: View): readonly (readonly [string, number, number])[] {
    return [...this.#highest].flatMap(([writer, counter]) => {
      const low = other.get(writer);
      return counter > low ? [[writer, low, counter] as const] : [];
    });
  }

  same(other: View): boolean {
    return this.past(other).length === 0 && other.past(this).length === 0;
  }
}
