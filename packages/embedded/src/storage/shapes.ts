import type { RowDecoder } from "./decoder";
import { RowShape, type Rows } from "./rows";

/** The artifact's call that answers a shape's names. */
interface ShapeSource {
  shapeRead(shape: number): string[];
}

/**
 * A store's pages decoded under the shapes they name by id (`Page::shape` in `crates/storage`):
 * each shape's names cross from the artifact once, on the first page that names it, and every
 * later page reuses what reading under them needs.
 */
export class Shapes {
  readonly #held = new Map<number, RowShape>();

  constructor(
    private readonly decoder: RowDecoder,
    private readonly source: ShapeSource,
  ) {}

  decode(shape: number, bytes: Uint8Array): Rows {
    let held = this.#held.get(shape);
    if (held === undefined) {
      held = new RowShape(this.source.shapeRead(shape));
      this.#held.set(shape, held);
    }
    return this.decoder.decode(held, bytes);
  }
}
