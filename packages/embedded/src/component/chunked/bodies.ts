/** {@link Parted} */
import type { Address } from "../../sequence/chunk/fold";
import type { Id } from "../server";
import { Parts } from "./parts";
import { type Store, stored } from "./store";
import type { Parted, Reseeded } from "../../../../../docs/spec/fields/log.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";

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
  /** {@link Composed} */
  readonly left?: true;
}

interface Part {
  readonly id: Id<"chunkBodies">;
  readonly bytes: number;
}

const keyed = (inc: number, address: Address | undefined): string =>
  address === undefined ? `${inc}` : `${inc} ${JSON.stringify(address)}`;

export class Bodies {
  readonly #held = new Map<string, Part[]>();
  readonly #due = new Map<string, Due>();

  constructor(
    private readonly store: Store,
    private readonly field: string,
    private generation: string | undefined,
    private born: boolean,
  ) {}

  /** {@link Reseeded} */
  reseed(generation: string | undefined): void {
    this.generation = generation;
    this.born = true;
  }

  async #read(inc: number, address: Address | undefined): Promise<Part[]> {
    const key = keyed(inc, address);
    const held = this.#held.get(key);
    if (held !== undefined) return held;
    const read = this.born
      ? []
      : (await this.store.parts(this.field, [inc], address))
          .flat()
          .map((doc) => ({ id: doc._id, bytes: doc.chunk.byteLength }));
    this.#held.set(key, read);
    return read;
  }

  write(inc: number, bytes: Uint8Array, address?: Address): void {
    this.#due.set(keyed(inc, address), { inc, address, pieces: Parts.encode(bytes), from: 0 });
  }

  delete(inc: number, address?: Address): void {
    this.#due.set(keyed(inc, address), { inc, address, pieces: [], from: 0 });
  }

  /** {@link Composed} */
  leave(inc: number, address: Address): void {
    this.#due.set(keyed(inc, address), { inc, address, pieces: [], from: 0, left: true });
  }

  state(bytes: Uint8Array, held: number | undefined): Held {
    const [first = new Uint8Array(), ...rest] = Parts.encode(bytes);
    if (rest.length > 0 || held !== undefined)
      this.#due.set(keyed(0, undefined), { inc: 0, address: undefined, pieces: rest, from: 1 });
    return { state: stored(first), ...(rest.length === 0 ? {} : { parts: rest.length }) };
  }

  /** {@link Floor} */
  async flush(): Promise<number> {
    let grown = 0;
    for (const due of this.#due.values()) grown += await this.#parts(due);
    this.#due.clear();
    return grown;
  }

  async #parts({ inc, address, pieces, from, left }: Due): Promise<number> {
    const held = await this.#read(inc, address);
    if (left === true) return held.reduce((grown, { bytes }) => grown - bytes, 0);
    const written: Part[] = [];
    let grown = 0;
    for (const [at, piece] of pieces.entries()) {
      const was = held[at];
      const part = from + at;
      grown += piece.byteLength - (was?.bytes ?? 0);
      if (was === undefined)
        written.push({
          id: await this.store.insert("chunkBodies", {
            field: this.field,
            ...(this.generation === undefined ? {} : { generation: this.generation }),
            ...(address === undefined ? {} : { address: [...address] }),
            inc,
            ...(part === 0 ? {} : { part }),
            chunk: stored(piece),
          }),
          bytes: piece.byteLength,
        });
      else {
        await this.store.patch("chunkBodies", was.id, { chunk: stored(piece) });
        written.push({ id: was.id, bytes: piece.byteLength });
      }
    }
    for (const { id, bytes } of held.slice(pieces.length)) {
      await this.store.delete("chunkBodies", id);
      grown -= bytes;
    }
    this.#held.set(keyed(inc, address), written);
    return grown;
  }
}
