/**
 * The one mint walk (architecture v2 D11, §7): a record mints from its clock in one walk, its
 * fields in record order, each field's edits in order, and in each edit its inserted scalars,
 * placed items and move placements in order. The `k`-th minted id is `writer ‖ (clock + k)`.
 * `crates/sequence/src/v2/mint.rs` is the same.
 */
import { Id, type Writer } from "../id";

export class Mint {
  constructor(
    readonly writer: Writer,
    public clock: number,
  ) {}

  /** The first of `count` ids, the walk moved past them. */
  take(count: number): Id {
    const first = new Id(this.writer, this.clock);
    this.clock += count;
    return first;
  }
}
