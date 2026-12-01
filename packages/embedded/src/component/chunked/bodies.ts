/**
 * {@link Parted}: the documents of a field's containers written as their parts, and its control's
 * state, whose first part the control holds and whose rest are parts at number 0, which no
 * container document takes (`Container.empty` numbers past it). A document is written once a
 * transaction however often its fold sets it, at {@link Bodies.flush}: Convex counts every write
 * of a document, a patch of one the transaction inserted among them.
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
  /** Each document's parts as the fold last set them, unwritten: its pieces and the first's part
   * number. */
  readonly #due = new Map<
    number,
    { readonly pieces: readonly Uint8Array[]; readonly from: number }
  >();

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

  /** Document `inc` written as `bytes` at {@link flush}. */
  write(inc: number, bytes: Uint8Array): void {
    this.#due.set(inc, { pieces: Parts.encode(bytes), from: 0 });
  }

  /** Every part of document `inc` deleted at {@link flush}. */
  delete(inc: number): void {
    this.#due.set(inc, { pieces: [], from: 0 });
  }

  /** The control's state `bytes`: its parts past the first written at number 0 at {@link flush},
   * and what the control holds. `held`: how many the control holds now, none for a control not
   * yet written. */
  state(bytes: Uint8Array, held: number | undefined): Held {
    const [first = new Uint8Array(), ...rest] = Parts.encode(bytes);
    if (rest.length > 0 || held !== undefined) this.#due.set(0, { pieces: rest, from: 1 });
    return { state: stored(first), ...(rest.length === 0 ? {} : { parts: rest.length }) };
  }

  /** Each document set since the last flush written as it was last set: each held part patched,
   * those past them inserted, and held ones past its end deleted. */
  async flush(): Promise<void> {
    for (const [inc, { pieces, from }] of this.#due) await this.#parts(inc, pieces, from);
    this.#due.clear();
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
