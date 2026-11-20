type Span = [number, number];

/**
 * The nodes each row inserted or struck in one text, as runs: a row's first run in place, and only
 * a row with a second run holds an array of the rest.
 */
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

  /** A row's runs in the order it made them. */
  spans(row: number): readonly (readonly [number, number])[] | undefined {
    const first = this.#first.get(row);
    if (first === undefined) return undefined;
    const more = this.#more.get(row);
    return more === undefined ? [first] : [first, ...more];
  }

  delete(row: number): void {
    this.#first.delete(row);
    this.#more.delete(row);
  }

  retain(keep: (row: number) => boolean): void {
    for (const row of this.#first.keys()) if (!keep(row)) this.delete(row);
  }
}
