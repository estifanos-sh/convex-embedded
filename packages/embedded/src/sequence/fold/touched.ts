type Span = [number, number];

export class Touched {
  readonly #first = new Map<number, Span>();
  readonly #more = new Map<number, Span[]>();

  touch(row: number, node: number, length: number): void {
    const more = this.#more.get(row);
    const last = more === undefined ? this.#first.get(row) : more.at(-1);
    if (last === undefined) this.#first.set(row, [node, length]);
    else if (last[0] + last[1] === node) last[1] += length;
    else if (more === undefined) this.#more.set(row, [[node, length]]);
    else more.push([node, length]);
  }

  spans(row: number): readonly (readonly [number, number])[] | undefined {
    const first = this.#first.get(row);
    if (first === undefined) return undefined;
    const more = this.#more.get(row);
    return more === undefined ? [first] : [first, ...more];
  }

  *runs(row: number): Generator<readonly [number, number]> {
    const first = this.#first.get(row);
    if (first !== undefined) yield first;
    yield* this.#more.get(row) ?? [];
  }

  delete(row: number): void {
    this.#first.delete(row);
    this.#more.delete(row);
  }

  take(taken: (row: number) => boolean): Span[] {
    const out: Span[] = [];
    for (const row of this.#first.keys())
      if (taken(row)) {
        for (const span of this.runs(row)) out.push([span[0], span[1]]);
        this.delete(row);
      }
    return out;
  }
}
