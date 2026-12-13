/** {@link Parted} */
import type { Address } from "../../sequence/chunk/fold";
import type { Id } from "../server";
import { Parts } from "./parts";
import { type Store, stored } from "./store";
import type { Parted } from "../../../../../docs/spec/fields/log.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

export interface Held {
  readonly state: ArrayBuffer;
  readonly parts?: number;
}

/** {@link Composed} */
interface Due {
  readonly inc: number;
  readonly address: Address | undefined;
  readonly pieces: readonly Uint8Array[];
  readonly from: number;
}

const keyed = (inc: number, address: Address | undefined): string =>
  address === undefined ? `${inc}` : `${inc} ${JSON.stringify(address)}`;

export class Bodies {
  readonly #held = new Map<string, Id<"chunkBodies">[]>();
  readonly #due = new Map<string, Due>();

  constructor(
    private readonly store: Store,
    private readonly field: string,
    private readonly born = false,
  ) {}

  async #read(inc: number, address: Address | undefined): Promise<Id<"chunkBodies">[]> {
    const key = keyed(inc, address);
    const held = this.#held.get(key);
    if (held !== undefined) return held;
    const read = this.born
      ? []
      : (await this.store.parts(this.field, [inc], address)).flat().map((doc) => doc._id);
    this.#held.set(key, read);
    return read;
  }

  write(inc: number, bytes: Uint8Array, address?: Address): void {
    this.#due.set(keyed(inc, address), { inc, address, pieces: Parts.encode(bytes), from: 0 });
  }

  delete(inc: number, address?: Address): void {
    this.#due.set(keyed(inc, address), { inc, address, pieces: [], from: 0 });
  }

  state(bytes: Uint8Array, held: number | undefined): Held {
    const [first = new Uint8Array(), ...rest] = Parts.encode(bytes);
    if (rest.length > 0 || held !== undefined)
      this.#due.set(keyed(0, undefined), { inc: 0, address: undefined, pieces: rest, from: 1 });
    return { state: stored(first), ...(rest.length === 0 ? {} : { parts: rest.length }) };
  }

  async flush(): Promise<void> {
    for (const due of this.#due.values()) await this.#parts(due);
    this.#due.clear();
  }

  async #parts({ inc, address, pieces, from }: Due): Promise<void> {
    const held = await this.#read(inc, address);
    const written: Id<"chunkBodies">[] = [];
    for (const [at, piece] of pieces.entries()) {
      const id = held[at];
      const part = from + at;
      if (id === undefined)
        written.push(
          await this.store.insert("chunkBodies", {
            field: this.field,
            ...(address === undefined ? {} : { address: [...address] }),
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
    this.#held.set(keyed(inc, address), written);
  }
}
