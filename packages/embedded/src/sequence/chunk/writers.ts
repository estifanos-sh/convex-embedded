import type { Writer } from "../writer";

export class Writers {
  readonly #index = new Map<string, number>();
  #given = 0;

  get(writer: Writer): number | undefined {
    return this.#index.get(writer.hex);
  }

  admit(writer: Writer): number {
    const held = this.#index.get(writer.hex);
    if (held !== undefined) return held;
    const index = this.#given++;
    this.#index.set(writer.hex, index);
    return index;
  }

  get given(): number {
    return this.#given;
  }
}
