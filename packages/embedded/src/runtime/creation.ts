import type { ClockSurface } from "../storage/types";

/**
 * A transaction's `_creationTime`s as Convex hands them out (convex-backend
 * `common/src/document.rs`, `CreationTime::increment`): the store's clock is read at the first
 * insert, and each later insert takes the next double up. The store's commit raises its clock
 * past every time it writes, so the next transaction starts after them.
 */
export class Creation {
  #next: DataView | undefined;

  constructor(private readonly clock: ClockSurface) {}

  next(): number {
    let next = this.#next;
    if (next === undefined) {
      next = this.#next = new DataView(new ArrayBuffer(8));
      next.setFloat64(0, this.clock.read());
    }
    const time = next.getFloat64(0);
    // A positive double's successor is its bit pattern plus one.
    const low = next.getUint32(4) + 1;
    next.setUint32(4, low);
    if (low > 0xffff_ffff) next.setUint32(0, next.getUint32(0) + 1);
    return time;
  }
}
