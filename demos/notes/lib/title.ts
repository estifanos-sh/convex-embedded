/**
 * One title edit: the text the draft showed (`base`), the next, and the title as the store holds
 * it (`view`), which the writer lays the edit onto.
 */
export type TitleEdit = { readonly base?: string; readonly next: string; readonly view: string };

/**
 * A title edited as a whole string: each write is one mutation of the title with the edit rebased
 * onto the title the device holds, so concurrent edits to the same title merge rather than
 * overwrite. It holds the draft an input shows: what was typed, and each read of the title once no
 * typed value is still to be authored. The edit resolves the string it wrote, which stands as the
 * device's title until a read newer than the write arrives.
 */
export class Title {
  #desired: { next: string; base: string | undefined } | undefined;
  #writing: Promise<void> | undefined;
  /** The base of a write that failed: the draft it was typed over is still unauthored. */
  #failed: { base: string | undefined } | undefined;
  #draft: string;
  #view: string;
  #reads = 0;
  readonly #listeners = new Set<() => void>();
  // Plain fields, not parameter properties: the deployment bundler evaluates this module, which
  // `documents.ts` imports, with Node's strip-only TypeScript.
  readonly #edit: (edit: TitleEdit) => Promise<string | undefined>;

  constructor(edit: (edit: TitleEdit) => Promise<string | undefined>, draft = "") {
    this.#edit = edit;
    this.#draft = draft;
    this.#view = draft;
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

  /** Whether the last write failed: the draft is typed text the deployment has not got. */
  get failed(): boolean {
    return this.#failed !== undefined;
  }

  /**
   * A read of the title, taken as the draft unless a typed value is still to be authored or its
   * write failed: a failed draft is kept, never read over, until a write of it or of a newer one
   * is sent. It must be called as the read arrives, never later: a read that arrived while a write
   * was pending can predate that write, and taking it once the write is authored would drop what
   * was typed.
   */
  read(title: string): void {
    this.#view = title;
    this.#reads++;
    if (this.pending || this.#failed !== undefined) return;
    this.#show(title);
  }

  /**
   * Writes `next`, superseding any write not yet authored; resolves once it is authored. `base` is
   * the text the draft showed before this edit: the edit is what changed from it, applied where
   * that text still stands, so an edit another writer made meanwhile is kept, not typed over. After
   * a failed write the edit is from the text that write was typed over, so writing the draft
   * again retries it.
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
      const reads = this.#reads;
      try {
        const written = await this.#edit(
          base === undefined ? { next, view: this.#view } : { base, next, view: this.#view },
        );
        if (written !== undefined && this.#reads === reads) this.#view = written;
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

/** The scalars `from` to `to` of a text, replaced by `inserted` scalars. */
export type Splice = { readonly from: number; readonly to: number; readonly inserted: number };

/**
 * `rebase`, with where the edit landed: the splices in ascending order, each against the offsets
 * of `current`, so what else `current` holds at an offset (a mark) can follow them (apply them
 * last to first).
 */
export function placed(current: string, base: string | undefined, next: string) {
  const scalars = Array.from(current);
  const spans = edit(scalars, base === undefined ? undefined : Array.from(base), Array.from(next));
  const parts: string[] = [];
  let at = 0;
  for (const span of spans) {
    parts.push(scalars.slice(at, span.from).join(""), span.text);
    at = span.to;
  }
  parts.push(scalars.slice(at).join(""));
  return {
    text: parts.join(""),
    splices: spans.map((span): Splice => ({
      from: span.from,
      to: span.to,
      inserted: Array.from(span.text).length,
    })),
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
 * The spans of `current` to replace, in ascending order. With a `base`, the edit is what changed
 * from `base` to `next` (a removal and an insertion at its start), and the other writer's change
 * is what changed from `base` to `current`. Every removed character that change did not touch is
 * removed, on either side of it; one it touched stays. The inserted text goes before the other's
 * change, or after it when the edit began inside it. With no base, `current` is replaced by `next`.
 */
function edit(
  current: readonly string[],
  base: readonly string[] | undefined,
  next: string[],
): { from: number; to: number; text: string }[] {
  if (base === undefined) {
    const { prefix, suffix } = shared(current, next);
    return [
      {
        from: prefix,
        to: current.length - suffix,
        text: next.slice(prefix, next.length - suffix).join(""),
      },
    ];
  }
  const changed = shared(base, next);
  const start = changed.prefix;
  const end = base.length - changed.suffix;
  const text = next.slice(start, next.length - changed.suffix).join("");
  const kept = shared(base, current);
  const tail = base.length - kept.suffix;
  const shift = current.length - base.length;
  const before = { from: start, to: Math.max(start, Math.min(end, kept.prefix)) };
  const after = {
    from: Math.min(end, Math.max(start, tail)) + shift,
    to: end + shift,
  };
  const inside = start > kept.prefix && start < tail;
  const at = inside ? current.length - kept.suffix : start <= kept.prefix ? start : start + shift;
  const spans = [before, after]
    .filter((span) => span.to > span.from)
    .map((span) => ({ ...span, text: "" }));
  if (text === "") return spans;
  const merge = spans.find((span) => span.from === at);
  if (merge !== undefined) merge.text = text;
  else {
    spans.push({ from: at, to: at, text });
    spans.sort((left, right) => left.from - right.from);
  }
  return spans;
}
