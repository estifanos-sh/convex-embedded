import type { PlanScalar, PlanScalarRun, TextHandle } from "@estifanos-sh/convex-embedded/node";

type Scalar = PlanScalar & { readonly value: string };

/**
 * A title edited as a whole string over its collaborative text field: each edit is one authored
 * group that retracts the scalars the edit removed and inserts what it typed, anchored to the
 * scalars it kept, so concurrent edits to the same title merge rather than overwrite.
 */
export class Title {
  #desired: string | undefined;
  #writing: Promise<void> | undefined;

  constructor(private readonly field: TextHandle) {}

  /** Whether a written value is still to be authored. */
  get pending(): boolean {
    return this.#writing !== undefined;
  }

  /** Settles once every value written so far is authored, or with the failure that stopped it. */
  get settled(): Promise<void> {
    return this.#writing ?? Promise.resolve();
  }

  /** The field's current text, one entry per Unicode scalar with the identity that wrote it. */
  async read(): Promise<Scalar[]> {
    const scalars: Scalar[] = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await this.field.root.list({ paginationOpts: { numItems: 64, cursor } });
      for (const run of page.page) {
        const values = Array.from(run.text);
        let index = 0;
        for (const written of run.scalars) {
          for (let offset = 0; offset < written.count; offset++) {
            scalars.push({
              operationId: written.operationId,
              scalarOffset: written.scalarOffset + offset,
              value: values[index++] ?? "",
            });
          }
        }
      }
      if (page.isDone) return scalars;
      cursor = page.continueCursor;
    }
  }

  /** Writes `next`, superseding any write not yet authored; resolves once it is authored. */
  write(next: string): Promise<void> {
    this.#desired = next;
    this.#writing ??= this.#drain().finally(() => {
      this.#writing = undefined;
    });
    return this.#writing;
  }

  async #drain(): Promise<void> {
    while (this.#desired !== undefined) {
      const next = Array.from(this.#desired);
      this.#desired = undefined;
      const current = await this.read();
      let prefix = 0;
      while (
        prefix < current.length &&
        prefix < next.length &&
        current[prefix]!.value === next[prefix]
      )
        prefix++;
      let suffix = 0;
      while (
        suffix + prefix < current.length &&
        suffix + prefix < next.length &&
        current[current.length - suffix - 1]!.value === next[next.length - suffix - 1]
      )
        suffix++;
      const removed = current.slice(prefix, current.length - suffix);
      const inserted = next.slice(prefix, next.length - suffix).join("");
      if (removed.length === 0 && inserted.length === 0) continue;
      await this.field.author((group) => {
        if (removed.length > 0) group.text.retract({ target: group.root, scalars: runs(removed) });
        if (inserted.length > 0) {
          const before = current[prefix - 1];
          const after = current[current.length - suffix];
          group.text.insert({
            target: group.root,
            at: before
              ? { type: "after", anchor: before }
              : after
                ? { type: "before", anchor: after }
                : { type: "start" },
            text: inserted,
          });
        }
        return null;
      });
    }
  }
}

function runs(scalars: readonly PlanScalar[]): PlanScalarRun[] {
  const result: PlanScalarRun[] = [];
  for (const { operationId, scalarOffset } of scalars) {
    const last = result.at(-1);
    if (last && last.operationId === operationId && last.scalarOffset + last.count === scalarOffset)
      result[result.length - 1] = { ...last, count: last.count + 1 };
    else result.push({ operationId, scalarOffset, count: 1 });
  }
  return result;
}
