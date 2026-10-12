/**
 * The page store's port (protocol §P3): where an engine reads and writes the pages it names. A page
 * is named by its store key, its scope and the id the engine derives from its content (a text
 * page's visible digest, which covers everything the page holds), so a page is never shared across
 * scopes and the store keeps no reference counts. `Memory` is the in-memory adapter the harnesses
 * run on; the device's store and the deployment's component each adapt their own.
 * `crates/sequence/src/store.rs` is the same port.
 */
import { Hex } from "../lib/digest";

/** What a page belongs to: one field's pages. */
export interface Scope {
  readonly field: Uint8Array;
}

export interface StoreKey {
  readonly scope: Scope;
  readonly id: Uint8Array;
}

export interface Pages {
  /** The page `key` names, when the store holds it. */
  read(key: StoreKey): Promise<Uint8Array | undefined>;
  write(key: StoreKey, bytes: Uint8Array): Promise<void>;
  delete(key: StoreKey): Promise<void>;
}

/** Pages held in memory. */
export class Memory implements Pages {
  readonly #pages = new Map<string, Uint8Array>();

  static #key(key: StoreKey): string {
    return `${Hex.encode(key.scope.field)}/${Hex.encode(key.id)}`;
  }

  /** How many pages, and how many bytes, the store holds. */
  get size(): readonly [number, number] {
    let bytes = 0;
    for (const page of this.#pages.values()) bytes += page.length;
    return [this.#pages.size, bytes];
  }

  async read(key: StoreKey): Promise<Uint8Array | undefined> {
    return this.#pages.get(Memory.#key(key));
  }

  async write(key: StoreKey, bytes: Uint8Array): Promise<void> {
    this.#pages.set(Memory.#key(key), bytes);
  }

  async delete(key: StoreKey): Promise<void> {
    this.#pages.delete(Memory.#key(key));
  }
}
