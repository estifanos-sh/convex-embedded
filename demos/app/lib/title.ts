import type { PlanToken, TextHandle } from "@estifanos-sh/convex-embedded/node";

type Selector = { readonly operationId: PlanToken; readonly scalarOffset: number };
type Scalar = Selector & { readonly value: string };
type Run = Selector & { readonly count: number };

/** One title edit in stable positions, as `documents.editTitle` takes it. */
export type TitleEdit = {
  readonly scalars: Run[];
  readonly at: { type: "start" | "end" } | { type: "before" | "after"; anchor: Selector };
  readonly text: string;
};

/**
 * A title edited as a whole string over its collaborative text field: each edit is one mutation
 * that retracts the scalars the edit removed and inserts what it typed, anchored to the scalars
 * it kept, so concurrent edits to the same title merge rather than overwrite.
 */
export class Title {
  #desired: { next: string; base: string | undefined } | undefined;
  #writing: Promise<void> | undefined;

  constructor(
    private readonly field: TextHandle,
    private readonly edit: (edit: TitleEdit) => Promise<unknown>,
  ) {}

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

  /**
   * Writes `next`, superseding any write not yet authored; resolves once it is authored. `base` is
   * the text the draft showed before this edit: the edit is what changed from it, applied where
   * that text still stands, so an edit another writer made meanwhile is kept, not typed over.
   */
  write(next: string, base?: string): Promise<void> {
    this.#desired = { next, base: this.#desired === undefined ? base : this.#desired.base };
    this.#writing ??= this.#drain().finally(() => {
      this.#writing = undefined;
    });
    return this.#writing;
  }

  async #drain(): Promise<void> {
    while (this.#desired !== undefined) {
      const next = Array.from(this.#desired.next);
      const base = this.#desired.base === undefined ? undefined : Array.from(this.#desired.base);
      this.#desired = undefined;
      const current = await this.read();
      const { from, to, inserted } = edit(
        current.map(({ value }) => value),
        base,
        next,
      );
      const removed = current.slice(from, to);
      if (removed.length === 0 && inserted.length === 0) continue;
      const before = current[from - 1];
      const after = current[to];
      await this.edit({
        scalars: runs(removed),
        at: before
          ? { type: "after", anchor: selector(before) }
          : after
            ? { type: "before", anchor: selector(after) }
            : { type: "start" },
        text: inserted,
      });
    }
  }
}

/** How many leading and trailing values `left` and `right` share, never overlapping. */
function shared(left: readonly string[], right: readonly string[]) {
  let prefix = 0;
  while (prefix < left.length && prefix < right.length && left[prefix] === right[prefix]) prefix++;
  let suffix = 0;
  while (
    suffix + prefix < left.length &&
    suffix + prefix < right.length &&
    left[left.length - suffix - 1] === right[right.length - suffix - 1]
  )
    suffix++;
  return { prefix, suffix };
}

/**
 * The span of `current` to replace and the text to put there. With a `base`, the edit is what
 * changed from `base` to `next`, placed where `base` still agrees with `current`; where another
 * writer changed the text it touches, and with no base, `current` is replaced by `next`.
 */
function edit(current: readonly string[], base: readonly string[] | undefined, next: string[]) {
  const whole = () => {
    const { prefix, suffix } = shared(current, next);
    return {
      from: prefix,
      to: current.length - suffix,
      inserted: next.slice(prefix, next.length - suffix).join(""),
    };
  };
  if (base === undefined) return whole();
  const changed = shared(base, next);
  const start = changed.prefix;
  const end = base.length - changed.suffix;
  const inserted = next.slice(start, next.length - changed.suffix).join("");
  const kept = shared(base, current);
  if (end <= kept.prefix) return { from: start, to: end, inserted };
  if (start >= base.length - kept.suffix) {
    const shift = current.length - base.length;
    return { from: start + shift, to: end + shift, inserted };
  }
  return whole();
}

function selector({ operationId, scalarOffset }: Selector): Selector {
  return { operationId, scalarOffset };
}

function runs(scalars: readonly Selector[]): Run[] {
  const result: Run[] = [];
  for (const { operationId, scalarOffset } of scalars) {
    const last = result.at(-1);
    if (
      last &&
      last.operationId.key === operationId.key &&
      last.scalarOffset + last.count === scalarOffset
    )
      result[result.length - 1] = { ...last, count: last.count + 1 };
    else result.push({ operationId, scalarOffset, count: 1 });
  }
  return result;
}
