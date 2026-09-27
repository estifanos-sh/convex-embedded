/**
 * The undo log of one transaction's staged writes. Nothing is recorded until a nested call marks
 * a point to roll back to; from then on each staged change records its inverse, so rolling back
 * costs what the nested call wrote and marking copies nothing.
 */
export class Journal {
  private entries: (() => void)[] | undefined;
  private rewinding = false;

  mark(): number {
    this.entries ??= [];
    return this.entries.length;
  }

  record(undo: () => void): void {
    if (!this.rewinding) this.entries?.push(undo);
  }

  rewind(mark: number): void {
    const { entries } = this;
    if (entries === undefined) return;
    this.rewinding = true;
    try {
      while (entries.length > mark) entries.pop()?.();
    } finally {
      this.rewinding = false;
    }
  }
}
