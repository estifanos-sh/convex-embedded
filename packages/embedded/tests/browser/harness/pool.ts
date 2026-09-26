/**
 * The engine's files inside a store's OPFS pool, read the way `crates/lsm/src/pool.rs` writes
 * them: a slot's first 4 KiB is its header, `[magic u32][name length u32][name]`, and the file
 * the header names starts after it.
 */
interface SlotHandle {
  getSize(): number;
  read(buffer: Uint8Array, options: { at: number }): number;
}

const MAGIC = 0x504f_4f4c;

export class Pool {
  static readonly HEADER = 4096;

  /** The engine file a slot holds, or `undefined` for a free slot. */
  static held(slot: SlotHandle): string | undefined {
    const header = new Uint8Array(Pool.HEADER);
    const read = slot.read(header, { at: 0 });
    if (read < 8) return undefined;
    const view = new DataView(header.buffer);
    if (view.getUint32(0, true) !== MAGIC) return undefined;
    const length = view.getUint32(4, true);
    if (8 + length > read) return undefined;
    return new TextDecoder().decode(header.subarray(8, 8 + length));
  }

  /** Whether an engine file name is one of the store's logs. */
  static log(name: string | undefined): boolean {
    return name !== undefined && /\.log\.\d+$/.test(name);
  }

  /** The slot among `slots` holding the store's current log, and the log's own size. */
  static current<Slot extends SlotHandle>(
    slots: Iterable<Slot>,
  ): { slot: Slot; size: number } | undefined {
    for (const slot of slots) {
      if (Pool.log(Pool.held(slot))) {
        return { slot, size: Math.max(0, slot.getSize() - Pool.HEADER) };
      }
    }
    return undefined;
  }
}
