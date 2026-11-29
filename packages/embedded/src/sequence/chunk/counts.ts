import type { Chunk } from "./codec";

/** What a fold's finish changes of a rich text's values: the chunks naming each id that it wrote,
 * less those it read, and the ids its ops gave. */
export class Counts {
  readonly counts = new Map<number, number>();
  readonly given = new Set<number>();

  /** Each id `chunk` names, counted `by`. */
  count(chunk: Chunk, by: number): void {
    const named = new Set<number>();
    for (const stretch of chunk.marks.stretches) {
      if (named.has(stretch.id)) continue;
      named.add(stretch.id);
      this.counts.set(stretch.id, (this.counts.get(stretch.id) ?? 0) + by);
    }
  }

  /** The ids whose entries a finish changes, in id order: each counted, and each given. */
  get changed(): (readonly [number, number])[] {
    return [...this.counts]
      .filter(([id, count]) => count !== 0 || this.given.has(id))
      .sort((a, b) => a[0] - b[0]);
  }

  get empty(): boolean {
    return this.changed.length === 0;
  }
}
