import { createContext } from "react";

/**
 * A scroll's end, as a FlatList's `onEndReached` reads it for a ScrollView: whether the scroll
 * shows its last screenful, and the next-page reads of the lists that close it, each called when
 * the scroll reaches its end and at once if it already shows it.
 */
export class End {
  readonly #reads = new Set<() => void>();
  #shown = false;

  /** Calls `read` whenever the scroll shows its end, until the returned stop. */
  hold(read: () => void): () => void {
    this.#reads.add(read);
    if (this.#shown) read();
    return () => void this.#reads.delete(read);
  }

  /** The scroll's offset, its visible height and its content's: within a screenful is its end. */
  measure(offset: number, visible: number, content: number): void {
    this.#shown = visible > 0 && content > 0 && offset + 2 * visible >= content;
    if (this.#shown) for (const read of this.#reads) read();
  }
}

/** The end of the scroll a list sits in, `undefined` outside one. */
export const Ends = createContext<End | undefined>(undefined);
