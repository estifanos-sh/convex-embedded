/**
 * A writer's tie: the first 8 bytes of its digest (`Writer.bytes[1..9]`), big-endian, held as two
 * u32 halves. A place at a position breaks a tie between two writers by it, so the order of two
 * writers' keys is the same whichever names they are known by (`lean/Embedded/Named.lean`,
 * `who_free`). One value is shared by every place of one writer a section or a writer holds.
 * `crates/sequence/src/chunk/key.rs` (`Tie`) is the same.
 */
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";
import { compare } from "../../lib/compare";

/** {@link Indexed} */
export class Tie {
  constructor(
    readonly hi: number,
    readonly lo: number,
  ) {}

  static decode(this: void, bytes: Uint8Array, at: number): Tie {
    const view = new DataView(bytes.buffer, bytes.byteOffset + at, 8);
    return new Tie(view.getUint32(0), view.getUint32(4));
  }

  encode(): Uint8Array {
    const out = new Uint8Array(8);
    const view = new DataView(out.buffer);
    view.setUint32(0, this.hi);
    view.setUint32(4, this.lo);
    return out;
  }

  order(other: Tie): number {
    return compare(this.hi, other.hi) || compare(this.lo, other.lo);
  }

  equal(other: Tie): boolean {
    return this === other || (this.hi === other.hi && this.lo === other.lo);
  }

  /** The jitter a dense position takes from its writer. */
  get seed(): number {
    return (this.hi ^ this.lo) >>> 0;
  }
}
