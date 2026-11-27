/**
 * One part of each store table's analysis, by table name, built at the first read of that table:
 * a context pays for the tables it reads, and only a walk of every table builds them all.
 */
export class Lookup<V> implements ReadonlyMap<string, V> {
  readonly #held = new Map<string, V | undefined>();
  #all: ReadonlyMap<string, V> | undefined;

  constructor(
    private readonly names: () => readonly string[],
    private readonly part: (name: string) => V | undefined,
  ) {}

  get(name: string): V | undefined {
    if (this.#held.has(name)) return this.#held.get(name);
    const part = this.part(name);
    this.#held.set(name, part);
    return part;
  }

  has(name: string): boolean {
    return this.get(name) !== undefined;
  }

  get size(): number {
    return this.#every.size;
  }

  forEach(each: (value: V, name: string, map: ReadonlyMap<string, V>) => void): void {
    for (const [name, value] of this.#every) each(value, name, this);
  }

  entries(): MapIterator<[string, V]> {
    return this.#every.entries();
  }

  keys(): MapIterator<string> {
    return this.#every.keys();
  }

  values(): MapIterator<V> {
    return this.#every.values();
  }

  [Symbol.iterator](): MapIterator<[string, V]> {
    return this.#every.entries();
  }

  get #every(): ReadonlyMap<string, V> {
    this.#all ??= new Map(
      this.names().flatMap((name) => {
        const value = this.get(name);
        return value === undefined ? [] : [[name, value] as const];
      }),
    );
    return this.#all;
  }
}
