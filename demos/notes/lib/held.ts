import type { Id } from "../convex/_generated/dataModel.ts";
import type { Row } from "./opener.ts";

type BlockId = Id<"blocks">;

/**
 * The blocks an editor holds, each under the key it was made under and the id its row was last
 * read at: one record, so a block keeps its input while its optimistic row becomes the row its run
 * lands (`convex/schema.ts`, blocks), and the outline's ids still find it.
 */
export class Held<B extends { readonly id: BlockId; readonly key: string }> {
  #ids = new Map<BlockId, B>();
  readonly #keyed = new Map<string, B>();

  get(id: BlockId): B | undefined {
    return this.#ids.get(id);
  }

  has(id: BlockId): boolean {
    return this.#ids.has(id);
  }

  keyed(key: string): B | undefined {
    return this.#keyed.get(key);
  }

  values(): IterableIterator<B> {
    return this.#ids.values();
  }

  /** `block`, about to read `row`, held under the row's key and id; an id it stood under before is let go. */
  hold(block: B, row: Row): void {
    if (block.id !== row._id && this.#ids.get(block.id) === block) this.#ids.delete(block.id);
    this.#keyed.set(row.key, block);
    this.#ids.set(row._id, block);
  }

  /** Holds the blocks of `rows` alone, each already held. */
  keep(rows: Iterable<Row>): void {
    const ids = new Map<BlockId, B>();
    const keys = new Set<string>();
    for (const row of rows) {
      const block = this.#keyed.get(row.key);
      if (block === undefined) continue;
      ids.set(row._id, block);
      keys.add(row.key);
    }
    for (const key of this.#keyed.keys()) if (!keys.has(key)) this.#keyed.delete(key);
    this.#ids = ids;
  }

  clear(): void {
    this.#ids = new Map();
    this.#keyed.clear();
  }
}
