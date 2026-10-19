import { hostedError } from "../lib/error";

/**
 * The ids one replay allocated through a hosted API the device could only reserve an ordinal
 * for: a scheduled function or an upload URL. The replay carried one reference per ordinal it
 * expected; the count must match once the handler returns. A run whose nested calls joined it
 * holds only the ids allocated since its last nested call, each by its ordinal across the run and
 * its nested calls; its join holds the rest until the run takes them back.
 */
export class Allocations {
  private readonly ids = new Map<number, string>();
  #next = 0;

  constructor(
    private readonly expected: ReadonlyArray<{ ordinal: number }>,
    private readonly message: string,
  ) {}

  /** How many ids the run and its nested calls allocated. */
  get count(): number {
    return this.#next;
  }

  async noted<Id extends string>(allocated: Promise<Id>): Promise<Id> {
    const id = await allocated;
    this.ids.set(this.#next++, id);
    return id;
  }

  finish(): void {
    const matched =
      this.expected.length === this.ids.size &&
      this.expected.every((reference, ordinal) => reference.ordinal === ordinal);
    if (!matched) throw hostedError("EMBEDDED_INVALID_ARGUMENT", this.message);
  }

  list(): string[] {
    return [...this.ids].sort(([a], [b]) => a - b).map(([, id]) => id);
  }

  /** The ids allocated since the last nested call, by ordinal. */
  flush(): Array<{ ordinal: number; id: string }> {
    return [...this.ids].map(([ordinal, id]) => ({ ordinal, id }));
  }

  /** From a nested call on, the join holds the ids so far, `count` of them. */
  hold(count: number): void {
    this.ids.clear();
    this.#next = count;
  }

  /** Takes back the ids the join held. */
  absorb(ids: ReadonlyArray<{ ordinal: number; id: string }>): void {
    for (const { ordinal, id } of ids) this.ids.set(ordinal, id);
  }
}
