/** One title write, as `documents.editTitle` takes it: the text the draft showed, and the next. */
export type TitleEdit = { readonly base?: string; readonly next: string };

/**
 * A title edited as a whole string: each write is one mutation that patches the collaborative
 * title with the edit rebased onto the title it finds, so concurrent edits to the same title
 * merge rather than overwrite. It holds the draft an input shows: what was typed, and each read
 * of the title once no typed value is still to be authored.
 */
export class Title {
  #desired: { next: string; base: string | undefined } | undefined;
  #writing: Promise<void> | undefined;
  /** The base of a write that failed: the draft it was typed over is still unauthored. */
  #failed: { base: string | undefined } | undefined;
  #draft: string;
  readonly #listeners = new Set<() => void>();
  // Plain fields, not parameter properties: the deployment bundler evaluates this module, which
  // `documents.ts` imports, with Node's strip-only TypeScript.
  readonly #edit: (edit: TitleEdit) => Promise<unknown>;

  constructor(edit: (edit: TitleEdit) => Promise<unknown>, draft = "") {
    this.#edit = edit;
    this.#draft = draft;
  }

  /** Whether a written value is still to be authored. */
  get pending(): boolean {
    return this.#writing !== undefined;
  }

  /** Settles once every value written so far is authored, or with the failure that stopped it. */
  get settled(): Promise<void> {
    return this.#writing ?? Promise.resolve();
  }

  /** The title the input shows. */
  get draft(): string {
    return this.#draft;
  }

  subscribe(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  /** A keystroke: the input now shows `next`, written as the edit from what it showed before. */
  type(next: string): Promise<void> {
    const base = this.#draft;
    this.#show(next);
    return this.write(next, base);
  }

  /**
   * A read of the title, taken as the draft unless a typed value is still to be authored; after a
   * failed write the title is the deployment's again, and the draft follows it. It must
   * be called as the read arrives, never later: a read that arrived while a write was pending can
   * predate that write, and taking it once the write is authored would drop what was typed.
   */
  read(title: string): void {
    if (this.pending) return;
    this.#failed = undefined;
    this.#show(title);
  }

  /**
   * Writes `next`, superseding any write not yet authored; resolves once it is authored. `base` is
   * the text the draft showed before this edit: the edit is what changed from it, applied where
   * that text still stands, so an edit another writer made meanwhile is kept, not typed over. After
   * a failed write the edit is from the text that write was typed over, so writing the draft
   * again retries it, until a read of the title replaces the draft.
   */
  write(next: string, base?: string): Promise<void> {
    const from = this.#failed === undefined ? base : this.#failed.base;
    this.#failed = undefined;
    this.#desired = { next, base: this.#desired === undefined ? from : this.#desired.base };
    this.#writing ??= this.#drain().finally(() => {
      this.#writing = undefined;
    });
    return this.#writing;
  }

  #show(draft: string): void {
    if (draft === this.#draft) return;
    this.#draft = draft;
    for (const listener of this.#listeners) listener();
  }

  async #drain(): Promise<void> {
    while (this.#desired !== undefined) {
      const { next, base } = this.#desired;
      this.#desired = undefined;
      try {
        await this.#edit(base === undefined ? { next } : { base, next });
      } catch (error) {
        this.#desired = undefined;
        this.#failed = { base };
        throw error;
      }
    }
  }
}

/**
 * The title `current` becomes once the edit from `base` to `next` lands on it: the change placed
 * where `base` still agrees with `current`; where another writer changed the text it touches, and
 * with no base, `next` itself.
 */
export function rebase(current: string, base: string | undefined, next: string): string {
  return placed(current, base, next).text;
}

/**
 * `rebase`, with where the edit landed: the scalars `from` to `to` of `current` became
 * `inserted`, so what else `current` holds at an offset (a mark) can follow it.
 */
export function placed(current: string, base: string | undefined, next: string) {
  const scalars = Array.from(current);
  const { from, to, inserted } = edit(
    scalars,
    base === undefined ? undefined : Array.from(base),
    Array.from(next),
  );
  return {
    text: [...scalars.slice(0, from), inserted, ...scalars.slice(to)].join(""),
    from,
    to,
    inserted: Array.from(inserted).length,
  };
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
 * changed from `base` to `next`, placed where `base` still agrees with `current`. Where another
 * writer changed the text it touches, both inserted texts are kept: this one goes before the
 * other's change, or after it when it began inside it, and only the characters of the removal
 * that no other change touched go. With no base, `current` is replaced by `next`.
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
  const length = current.length - kept.suffix;
  if (start < kept.prefix) return { from: start, to: Math.min(end, kept.prefix), inserted };
  return { from: length, to: length, inserted };
}
