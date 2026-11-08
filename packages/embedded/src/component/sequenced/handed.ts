import { Tail, type Tailed } from "./tail";
import { View } from "./view";
import type { Delta } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Delta}: the tail a push holds, which each call's answer raises and never replaces. */
export class Handed {
  readonly #rows = new Map<string, Tailed["rows"][number]>();
  readonly #lists = new Map<string, NonNullable<Tailed["lists"]>[number]>();
  readonly #ids = new Map<string, NonNullable<Tailed["ids"]>[number]>();
  readonly #absorbed = new Map<string, NonNullable<Tailed["absorbed"]>[number]>();
  readonly #covered = new View();
  readonly #fixed = new View();
  readonly #shown = new View();
  #digest: string | undefined;
  #opened = false;

  constructor(private readonly base?: Tailed) {
    if (base === undefined) return;
    this.#raise(base);
    for (const absorbed of base.absorbed ?? []) this.#absorbed.set(absorbed.slot, absorbed);
  }

  #raise({ covered, fixed, shown, digest, opened }: Tailed): void {
    for (const [view, bytes] of [
      [this.#covered, covered],
      [this.#fixed, fixed],
      [this.#shown, shown],
    ] as const)
      for (const [writer, counter] of View.decode(bytes).held) view.raise(writer, counter);
    if (digest !== undefined) this.#digest = digest;
    if (opened === true) this.#opened = true;
  }

  merge(delta: Tailed): this {
    this.#raise(delta);
    for (const row of delta.rows) this.#rows.set(Tail.key(row), row);
    for (const listed of delta.lists ?? []) this.#lists.set(listed.slot, listed);
    for (const keyed of delta.ids ?? []) this.#ids.set(keyed.id, keyed);
    for (const absorbed of delta.absorbed ?? []) this.#absorbed.set(absorbed.slot, absorbed);
    return this;
  }

  get wire(): Tailed {
    return {
      covered: this.#covered.bytes,
      fixed: this.#fixed.bytes,
      shown: this.#shown.bytes,
      ...(this.#digest === undefined ? {} : { digest: this.#digest }),
      ...(this.#opened ? { opened: true as const } : {}),
      rows: [...(this.base?.rows ?? []), ...this.#rows.values()],
      lists: [...(this.base?.lists ?? []), ...this.#lists.values()],
      ids: [...(this.base?.ids ?? []), ...this.#ids.values()],
      ...(this.#absorbed.size === 0 ? {} : { absorbed: [...this.#absorbed.values()] }),
    };
  }
}
