import type { Chunk } from "./codec";

export class Counts {
  readonly counts = new Map<number, number>();
  readonly given = new Set<number>();

  count(chunk: Chunk, by: number): void {
    const named = new Set<number>();
    for (const stretch of chunk.marks.stretches) {
      if (named.has(stretch.id)) continue;
      named.add(stretch.id);
      this.counts.set(stretch.id, (this.counts.get(stretch.id) ?? 0) + by);
    }
  }
}
