import { EmbeddedInvariantError } from "../../lib/error";
import type { OrderPage } from "../../sequence/v2/order";
import { Key, type Nodes, type Page } from "../../sequence/v2/store";

/** The version a frame's own pages are keyed at: past every version and every fold's. */
export const FRAME = Number.MAX_SAFE_INTEGER;

/**
 * The order pages a `B` changed, persisted to memory at `FRAME` (`Branch.frame`): every page it
 * left as the version or a fold's space holds it keeps its row's key, so a frame carries only
 * what it changed. What it retires stays the version's.
 */
export class Overlay implements Nodes {
  readonly #pages = new Map<string, Page>();

  read(key: Key): Page {
    const page = this.#pages.get(key.key);
    if (page === undefined)
      throw new EmbeddedInvariantError(`sequencer: no frame page at ${key.key}`);
    return page;
  }

  held(key: Key): Page | undefined {
    return this.#pages.get(key.key);
  }

  write(page: Page): Key {
    const key = new Key(page.position, FRAME);
    this.#pages.set(key.key, page);
    return key;
  }

  retire(): void {}

  drop(): void {}

  /** Every page written, with its key. */
  written(): (readonly [Key, Page])[] {
    return [...this.#pages.values()].map((page) => [new Key(page.position, FRAME), page]);
  }

  /** The order pages written. */
  pages(): OrderPage[] {
    return [...this.#pages.values()].flatMap((page) => (page.tree === "order" ? [page] : []));
  }
}
