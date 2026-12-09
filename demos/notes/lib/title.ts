/** One title edit: the text the input showed (`base`), and the next. */
export type TitleEdit = { readonly base?: string; readonly next: string };

/** docs/spec/mutations/settlement.yaml, Answered; docs/spec/principles.yaml, NoLoss */
type TitleState =
  | { readonly kind: "settled" }
  | { readonly kind: "sent"; readonly writes: number; readonly covered: number }
  | {
      readonly kind: "failed";
      readonly base: string | undefined;
      readonly writes: number;
      readonly covered: number;
    };

/**
 * A title edited as a whole string: each keystroke is one write of the edit from what the input
 * showed to what it shows, called as it is typed, never held: the client runs a device's writes
 * in the order they were made and keeps each from its call (docs/spec/principles.yaml, NoLoss),
 * and the write's handler lays the edit onto the title as it reads it, so concurrent edits merge
 * rather than overwrite. It holds the draft an input shows: what was typed, and each read of the
 * title once no write is still to resolve.
 */
export class Title {
  #state: TitleState = { kind: "settled" };
  #serial = 0;
  #writing: Promise<void> = Promise.resolve();
  #draft: string;
  readonly #listeners = new Set<() => void>();
  // Plain fields, not parameter properties: the deployment bundler evaluates this module, which
  // `lib/rich.ts` imports, with Node's strip-only TypeScript.
  readonly #edit: (edit: TitleEdit) => Promise<unknown>;

  constructor(edit: (edit: TitleEdit) => Promise<unknown>, draft = "") {
    this.#edit = edit;
    this.#draft = draft;
  }

  /** Whether a written value is still to resolve. */
  get pending(): boolean {
    return this.#state.kind !== "settled" && this.#state.writes > 0;
  }

  /** Settles once every value written so far resolved, with the last one's outcome. */
  get settled(): Promise<void> {
    return this.#writing;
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

  /** Whether a write failed: the draft is typed text the deployment has not got. */
  get failed(): boolean {
    return this.#state.kind === "failed";
  }

  /**
   * A read of the title, taken as the draft unless a write is still to resolve or one failed: a
   * failed draft is kept, never read over, until a write of it or of a newer one is sent. A read
   * that arrived while a write was pending can predate it; once the last resolves, the next read
   * answers at or after it (docs/spec/mutations/settlement.yaml, Answered).
   */
  read(title: string): void {
    if (this.#state.kind !== "settled") return;
    this.#show(title);
  }

  /**
   * Writes `next` now; resolves once it is written. `base` is the text the draft showed before
   * this edit: the edit is what changed from it, applied where that text still stands, so an edit
   * another writer made meanwhile is kept, not typed over. After a failed write the edit is from
   * the text that write was typed over, so writing the draft again retries it.
   */
  write(next: string, base?: string): Promise<void> {
    const state = this.#state;
    const from = state.kind === "failed" ? state.base : base;
    const serial = ++this.#serial;
    this.#state = {
      kind: "sent",
      writes: (state.kind === "settled" ? 0 : state.writes) + 1,
      covered: state.kind === "failed" ? serial : state.kind === "sent" ? state.covered : 0,
    };
    const written = this.#edit(from === undefined ? { next } : { base: from, next }).then(
      () => this.#answered(serial, undefined),
      (error: unknown) => {
        this.#answered(serial, { base: from });
        throw error;
      },
    );
    void written.catch(() => undefined);
    const before = this.#writing;
    this.#writing = before.then(
      () => written,
      () => written,
    );
    return this.#writing;
  }

  #answered(serial: number, refused: { base: string | undefined } | undefined): void {
    const state = this.#state;
    if (state.kind === "settled") return;
    const writes = state.writes - 1;
    if (state.kind === "failed") this.#state = { ...state, writes };
    else if (refused !== undefined && serial >= state.covered)
      this.#state = { kind: "failed", base: refused.base, writes, covered: state.covered };
    else this.#state = writes === 0 ? { kind: "settled" } : { ...state, writes };
  }

  #show(draft: string): void {
    if (draft === this.#draft) return;
    this.#draft = draft;
    for (const listener of this.#listeners) listener();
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
