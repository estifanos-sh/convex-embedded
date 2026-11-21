import { getTimerTime } from "../../src/lib/time";
import type { Slot } from "../../src/storage/slot";

/**
 * A host's slot, its reads and writes counted and timed: the device keys' apart from the store
 * key's, the slot named `key`.
 */
export class Counted implements Slot {
  reads = 0;
  writes = 0;
  empties = 0;
  /** Reads and writes of the store key's slot. */
  stored = { reads: 0, writes: 0 };
  /** The milliseconds the host's slot spent in its reads and its writes. */
  readMs = 0;
  writeMs = 0;
  /** The slot last read, which a torn row tears. */
  name: string | undefined;

  constructor(
    private readonly slot: Slot,
    private readonly key: string,
  ) {}

  async read(name: string): Promise<Uint8Array | undefined> {
    if (name === this.key) {
      this.stored.reads += 1;
      return await this.slot.read(name);
    }
    this.reads += 1;
    this.name = name;
    const start = getTimerTime();
    try {
      return await this.slot.read(name);
    } finally {
      this.readMs += getTimerTime() - start;
    }
  }

  async fill(name: string, secret: Uint8Array): Promise<void> {
    if (name === this.key) {
      this.stored.writes += 1;
      return await this.slot.fill(name, secret);
    }
    this.writes += 1;
    const start = getTimerTime();
    try {
      await this.slot.fill(name, secret);
    } finally {
      this.writeMs += getTimerTime() - start;
    }
  }

  async empty(name: string): Promise<void> {
    this.empties += 1;
    await this.slot.empty(name);
  }
}
