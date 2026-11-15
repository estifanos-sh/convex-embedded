/**
 * A field's writer dictionary: every writer whose record the field folded, by the index its keys
 * name. The fold gives an index at the fold of a writer's first record, in fold order from 0, and
 * never takes one back; an entry is a document of its own, which no push writes, and a check reads
 * only its own writer's entry, until it has an index. `crates/sequence/src/chunk/writers.rs` is
 * the same.
 */
import type { Writer } from "../id";

export class Writers {
  readonly #index = new Map<string, number>();
  #given = 0;

  get(writer: Writer): number | undefined {
    return this.#index.get(writer.hex);
  }

  /** The writer's index, given now if it has none. */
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
