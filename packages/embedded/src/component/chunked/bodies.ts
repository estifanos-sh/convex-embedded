/** {@link Parted} */
import type { Id } from "../server";
import { Parts } from "./parts";
import { type Store, stored } from "./store";
import type { Parted } from "../../../../../docs/spec/fields/log.yaml";

export interface Held {
  readonly state: ArrayBuffer;
  readonly parts?: number;
}

export class Bodies {
  readonly #held = new Map<number, Id<"chunkBodies">[]>();
  readonly #due = new Map<
    number,
    { readonly pieces: readonly Uint8Array[]; readonly from: number }
  >();

  constructor(
    private readonly store: Store,
    private readonly field: string,
    private readonly born = false,
  ) {}

  async #read(inc: number): Promise<Id<"chunkBodies">[]> {
    const held = this.#held.get(inc);
    if (held !== undefined) return held;
    const read = this.born
      ? []
      : (await this.store.parts(this.field, [inc])).flat().map((doc) => doc._id);
    this.#held.set(inc, read);
    return read;
  }

  write(inc: number, bytes: Uint8Array): void {
    this.#due.set(inc, { pieces: Parts.encode(bytes), from: 0 });
  }

  delete(inc: number): void {
    this.#due.set(inc, { pieces: [], from: 0 });
  }

  state(bytes: Uint8Array, held: number | undefined): Held {
    const [first = new Uint8Array(), ...rest] = Parts.encode(bytes);
    if (rest.length > 0 || held !== undefined) this.#due.set(0, { pieces: rest, from: 1 });
    return { state: stored(first), ...(rest.length === 0 ? {} : { parts: rest.length }) };
  }

  async flush(): Promise<void> {
    for (const [inc, { pieces, from }] of this.#due) await this.#parts(inc, pieces, from);
    this.#due.clear();
  }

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
