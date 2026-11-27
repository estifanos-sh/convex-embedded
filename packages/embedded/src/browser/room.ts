import { EmbeddedInvariantError } from "../lib/error";
import type { Room } from "../lib/writer";
import type { WasmInstance } from "./instance";

/**
 * The block of the module's linear memory a core's inputs are written into in place, so a frame
 * is copied once, as it is encoded, and the core reads it where it lies. The block is kept across
 * turns; it grows by half again, and `close` frees it. Linear memory is never given back to the
 * browser, so the block grows in place where the allocator can extend it, never holding an old
 * and a new block at once: it stays within 1.5 times the largest turn written to it while its
 * growth stays geometric.
 */
export class WasmRoom implements Room {
  private block = 0;
  private capacity = 0;

  constructor(private readonly instance: WasmInstance) {}

  grow(_buffer: Uint8Array<ArrayBuffer>, _kept: number, needed: number): Uint8Array<ArrayBuffer> {
    const { exports } = this.instance;
    if (needed > this.capacity) {
      const capacity = Math.max(needed, this.capacity + (this.capacity >> 1));
      this.block = exports.binding_realloc(this.block, this.capacity, capacity);
      this.capacity = capacity;
    }
    const end = this.block + this.capacity;
    return this.instance.view(end).subarray(this.block, end);
  }

  /** Where `inputs`, written in this room, lie in linear memory. */
  at(inputs: Uint8Array<ArrayBuffer>): number {
    if (inputs.length === 0) return 0;
    if (inputs.buffer !== this.instance.memory.buffer || inputs.byteOffset !== this.block) {
      throw new EmbeddedInvariantError("a core's inputs were not written in its room");
    }
    return this.block;
  }

  close(): void {
    if (this.block !== 0) this.instance.exports.binding_free(this.block, this.capacity);
    this.block = 0;
    this.capacity = 0;
  }
}
