import { Tail, type Tailed } from "./tail";
import { View } from "./view";
import type { Delta, Highest } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Delta}: the tail a push holds, which each call's answer raises and never replaces. */
export class Handed {
  readonly #rows = new Map<string, Tailed["rows"][number]>();
  readonly #lists = new Map<string, NonNullable<Tailed["lists"]>[number]>();
  readonly #ids = new Map<string, NonNullable<Tailed["ids"]>[number]>();
  readonly #covered = new View();
  readonly #fixed = new View();
  readonly #shown = new View();
  #digest: string | undefined;
  #opened = false;

  constructor(private readonly base?: Tailed) {
    if (base !== undefined) this.#raise(base);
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
    return this;
  }

  /** {@link Highest}: the wire with only the ids `named` holds. */
  named(named: ReadonlySet<string>): Tailed {
    const wire = this.wire;
    return { ...wire, ids: wire.ids?.filter(({ id }) => named.has(id)) };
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
    };
  }
}
