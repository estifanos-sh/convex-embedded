import { hostedError } from "../lib/error";

/**
 * The ids one replay allocated through a hosted API the device could only reserve an ordinal
 * for: a scheduled function or an upload URL. The replay carried one reference per ordinal it
 * expected; the count must match once the handler returns.
 */
export class Allocations {
  private readonly ids: string[] = [];

  constructor(
    private readonly expected: ReadonlyArray<{ ordinal: number }>,
    private readonly message: string,
  ) {}

  async noted<Id extends string>(allocated: Promise<Id>): Promise<Id> {
    const id = await allocated;
    this.ids.push(id);
    return id;
  }

  finish(): void {
    const matched =
      this.expected.length === this.ids.length &&
      this.expected.every((reference, ordinal) => reference.ordinal === ordinal);
    if (!matched) throw hostedError("EMBEDDED_INVALID_ARGUMENT", this.message);
  }

  list(): string[] {
    return [...this.ids];
  }

  /** Takes up the ids a nested call that joined this run left. */
  take(ids: readonly string[]): void {
    this.ids.splice(0, this.ids.length, ...ids);
  }
}
