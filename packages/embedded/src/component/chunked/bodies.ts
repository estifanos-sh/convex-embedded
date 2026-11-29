/**
 * {@link Parted}: the documents of a field's containers written as their parts, and its control's
 * state, whose first part the control holds and whose rest are parts at number 0, which no
 * container document takes (`Container.empty` numbers past it).
 */
import { Parts } from "./parts";
import { type Store, stored } from "./store";
import type { Parted } from "../../../../../docs/spec/fields/log.yaml";

/** What a control holds of its state: its first part, and how many follow, absent for none. */
export interface Held {
  readonly state: ArrayBuffer;
  readonly parts?: number;
}

export class Bodies {
  constructor(
    private readonly store: Store,
    private readonly field: string,
  ) {}

  /** Document `inc` written as `bytes`: each held part patched, those past them inserted, and
   * held ones past its end deleted. */
  async write(inc: number, bytes: Uint8Array): Promise<void> {
    await this.#parts(inc, Parts.encode(bytes), 0);
  }

  /** Every part of document `inc` deleted. */
  async delete(inc: number): Promise<void> {
    for (const doc of (await this.store.parts(this.field, [inc])).flat())
      await this.store.delete("chunkBodies", doc._id);
  }

  /** The control's state `bytes`: its parts past the first written at number 0, and what the
   * control holds. `held`: how many the control holds now, none for a control not yet written. */
  async state(bytes: Uint8Array, held: number | undefined): Promise<Held> {
    const [first = new Uint8Array(), ...rest] = Parts.encode(bytes);
    if (rest.length > 0 || held !== undefined) await this.#parts(0, rest, 1);
    return { state: stored(first), ...(rest.length === 0 ? {} : { parts: rest.length }) };
  }

  /** Document `inc`'s parts numbered from `from` reconciled with `pieces`. */
  async #parts(inc: number, pieces: readonly Uint8Array[], from: number): Promise<void> {
    const held = (await this.store.parts(this.field, [inc])).flat();
    for (const [at, piece] of pieces.entries()) {
      const doc = held[at];
      const part = from + at;
      if (doc === undefined)
        await this.store.insert("chunkBodies", {
          field: this.field,
          inc,
          ...(part === 0 ? {} : { part }),
          chunk: stored(piece),
        });
      else await this.store.patch("chunkBodies", doc._id, { chunk: stored(piece) });
    }
    for (const doc of held.slice(pieces.length)) await this.store.delete("chunkBodies", doc._id);
  }
}
