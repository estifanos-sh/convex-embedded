interface Node {
  readonly id: number;
  readonly next: Map<string, Node>;
}

/** Interns a tuple of strings as one number through nested maps, so a tuple keys a `Map` or `Set`. */
export class Addresses {
  #count = 0;
  readonly #root: Node = { id: this.#count++, next: new Map() };

  /** The tuple's address, the same for every call with the same parts in this instance. */
  get(...parts: readonly string[]): number {
    let node = this.#root;
    for (const part of parts) {
      let child = node.next.get(part);
      if (child === undefined) {
        child = { id: this.#count++, next: new Map() };
        node.next.set(part, child);
      }
      node = child;
    }
    return node.id;
  }
}
