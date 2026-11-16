import type { RowDecoder } from "./decoder";
import { RowShape } from "./row-shape";
import type { Rows } from "./rows";

import type { StoreReads } from "./reads";

/**
 * A store's pages decoded under the shapes they name by id (`Page::shape` in `crates/storage`):
 * each shape's names cross from the artifact once, on the first page that names it, and every
 * later page reuses what reading under them needs.
 */
export class Shapes {
  readonly #held = new Map<number, Promise<RowShape>>();

  constructor(
    private readonly decoder: RowDecoder,
    private readonly source: StoreReads,
  ) {}

  async decode(shape: number, bytes: Uint8Array): Promise<Rows> {
    let held = this.#held.get(shape);
    if (held === undefined) {
      held = this.source
        .one({ kind: "names", shape }, "names")
        .then(({ names }) => new RowShape(names));
      this.#held.set(shape, held);
      void held.catch(() => this.#held.delete(shape));
    }
    return this.decoder.decode(await held, bytes);
  }
}
