/**
 * A sequence's elements in chunks of bounded length: what a branch applies a replay's output to,
 * at a cost of the chunk an edit lands in and a walk past the chunks before it.
 */
const CHUNK = 1024;

export class Chunks<C> {
  readonly #chunks: C[][] = [];
  #length = 0;

  get length(): number {
    return this.#length;
  }

  /** The chunk holding `pos` and the offset in it; the end's when `pos` is the length. */
  #find(pos: number): [number, number] {
    let left = pos;
    const chunks = this.#chunks;
    for (let at = 0; at < chunks.length; at++) {
      const length = (chunks[at] as C[]).length;
      if (left < length || (left === length && at === chunks.length - 1)) return [at, left];
      left -= length;
    }
    return [chunks.length, 0];
  }

  insert(pos: number, content: readonly C[]): void {
    if (content.length === 0) return;
    const [at, offset] = this.#find(pos);
    const chunk = this.#chunks[at];
    // Joined, not spliced in as arguments: a paste can pass the engine's argument limit.
    if (chunk === undefined) this.#chunks.push([...content]);
    else this.#chunks[at] = chunk.slice(0, offset).concat(content, chunk.slice(offset));
    this.#length += content.length;
    const grown = this.#chunks[at] as C[];
    if (grown.length > CHUNK * 2) {
      const pieces: C[][] = [];
      for (let start = 0; start < grown.length; start += CHUNK)
        pieces.push(grown.slice(start, start + CHUNK));
      this.#chunks.splice(at, 1, ...pieces);
    }
  }

  remove(pos: number, len: number): void {
    let left = len;
    while (left > 0) {
      const [at, offset] = this.#find(pos);
      const chunk = this.#chunks[at];
      if (chunk === undefined) return;
      const taken = Math.min(left, chunk.length - offset);
      chunk.splice(offset, taken);
      if (chunk.length === 0) this.#chunks.splice(at, 1);
      left -= taken;
      this.#length -= taken;
    }
  }

  toArray(): C[] {
    return this.#chunks.flat();
  }
}
