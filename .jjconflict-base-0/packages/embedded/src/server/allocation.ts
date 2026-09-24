import { ConvexError } from "convex/values";

/**
 * The ids one replay allocated through a hosted API the device could only reserve an ordinal
 * for: a scheduled function or an upload URL. The replay carried one reference per ordinal it
 * expected; the count must match once the handler returns.
 */
export class Allocations {
  private readonly ids: string[] = [];

  constructor(
    private readonly mutationId: string,
    private readonly expected: ReadonlyArray<{ mutationId: string; ordinal: number }>,
    private readonly code: string,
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
      this.expected.every(
        (reference, ordinal) =>
          reference.mutationId === this.mutationId && reference.ordinal === ordinal,
      );
    if (!matched) throw new ConvexError({ code: this.code, message: this.message });
  }

  list(): string[] {
    return [...this.ids];
  }
}
