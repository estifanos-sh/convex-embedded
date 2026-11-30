/**
 * {@link Parted}: the documents of a field's containers written as their parts, and its control's
 * state, whose first part the control holds and whose rest are parts at number 0, which no
 * container document takes (`Container.empty` numbers past it).
 */
import type { Id } from "../server";
import { Parts } from "./parts";
import { type Store, stored } from "./store";
import type { Parted } from "../../../../../docs/spec/fields/log.yaml";

/** What a control holds of its state: its first part, and how many follow, absent for none. */
export interface Held {
  readonly state: ArrayBuffer;
  readonly parts?: number;
}

export class Bodies {
  /** Each document's parts as this transaction read or wrote them, by number. */
  readonly #held = new Map<number, Id<"chunkBodies">[]>();

  /** `born`: the field started in this transaction, so it holds no part this one did not write. */
  constructor(
    private readonly store: Store,
    private readonly field: string,
    private readonly born = false,
  ) {}

  /** Document `inc`'s parts, in order, read once. */
  async #read(inc: number): Promise<Id<"chunkBodies">[]> {
    const held = this.#held.get(inc);
    if (held !== undefined) return held;
    const read = this.born
      ? []
      : (await this.store.parts(this.field, [inc])).flat().map((doc) => doc._id);
    this.#held.set(inc, read);
    return read;
  }

  /** Document `inc` written as `bytes`: each held part patched, those past them inserted, and
   * held ones past its end deleted. */
  async write(inc: number, bytes: Uint8Array): Promise<void> {
    await this.#parts(inc, Parts.encode(bytes), 0);
  }

  /** Every part of document `inc` deleted. */
  async delete(inc: number): Promise<void> {
    for (const id of await this.#read(inc)) await this.store.delete("chunkBodies", id);
    this.#held.set(inc, []);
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
    const held = await this.#read(inc);
    const written: Id<"chunkBodies">[] = [];
    for (const [at, piece] of pieces.entries()) {
      const id = held[at];
      const part = from + at;
      if (id === undefined)
        written.push(
          await this.store.insert("chunkBodies", {
            field: this.field,
            inc,
            ...(part === 0 ? {} : { part }),
            chunk: stored(piece),
          }),
        );
      else {
        await this.store.patch("chunkBodies", id, { chunk: stored(piece) });
        written.push(id);
      }
    }
    for (const id of held.slice(pieces.length)) await this.store.delete("chunkBodies", id);
    this.#held.set(inc, written);
  }
}
