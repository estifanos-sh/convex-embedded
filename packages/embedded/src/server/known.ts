import { hostedError } from "../lib/error";
import type { Fingerprint, Known } from "../../../../docs/spec/sync/pages.yaml";

/**
 * {@link Known}, {@link Fingerprint}: the fingerprints a read names, 8 bytes each, held as their
 * two big-endian words in an open-addressed table, so building it and asking it allocate nothing a
 * fingerprint. A fingerprint's words are already a hash's, so its second word places it.
 */
export class KnownPrints {
  readonly #words: Uint32Array;
  /** Each slot a fingerprint's index plus one, 0 where empty; twice as many slots as fingerprints. */
  readonly #slots: Int32Array;
  readonly #mask: number;
  #size = 0;

  constructor(packed: ArrayBuffer) {
    if (packed.byteLength % 8 !== 0)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded page fingerprints are 8 bytes each.",
      );
    const count = packed.byteLength / 8;
    const view = new DataView(packed);
    this.#words = new Uint32Array(count * 2);
    let slots = 2;
    while (slots < count * 2) slots *= 2;
    this.#slots = new Int32Array(slots);
    this.#mask = slots - 1;
    for (let at = 0; at < count; at += 1) {
      const high = view.getUint32(at * 8);
      const low = view.getUint32(at * 8 + 4);
      let slot = low & this.#mask;
      for (;;) {
        const held = this.#slots[slot] ?? 0;
        if (held === 0) {
          this.#words[this.#size * 2] = high;
          this.#words[this.#size * 2 + 1] = low;
          this.#size += 1;
          this.#slots[slot] = this.#size;
          break;
        }
        if (this.#words[held * 2 - 2] === high && this.#words[held * 2 - 1] === low) break;
        slot = (slot + 1) & this.#mask;
      }
    }
  }

  /** How many distinct fingerprints it holds. */
  get size(): number {
    return this.#size;
  }

  /** Whether it holds the fingerprint at byte `at` of `prints`. */
  has(prints: DataView, at: number): boolean {
    if (this.#size === 0) return false;
    const high = prints.getUint32(at);
    const low = prints.getUint32(at + 4);
    for (let slot = low & this.#mask; ; slot = (slot + 1) & this.#mask) {
      const held = this.#slots[slot] ?? 0;
      if (held === 0) return false;
      if (this.#words[held * 2 - 2] === high && this.#words[held * 2 - 1] === low) return true;
    }
  }
}
