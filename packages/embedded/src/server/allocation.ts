import { hostedError } from "../lib/error";
import type { Allocated } from "../../../../docs/spec/mutations/scheduler.yaml";

/** {@link Allocated} */
export class Allocations {
  private readonly ids = new Map<number, string>();
  #next = 0;

  constructor(
    private readonly expected: ReadonlyArray<{ ordinal: number }>,
    private readonly message: string,
  ) {}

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

  answer(): Array<{ ordinal: number; id: string }> {
    return [...this.ids].map(([ordinal, id]) => ({ ordinal, id }));
  }

  hold(count: number): void {
    this.#next = count;
  }

  absorb(ids: ReadonlyArray<{ ordinal: number; id: string }>): void {
    for (const { ordinal, id } of ids) this.ids.set(ordinal, id);
  }
}
