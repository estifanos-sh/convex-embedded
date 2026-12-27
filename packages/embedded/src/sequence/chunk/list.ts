/** {@link Diff} */

import { Writer as Bytes } from "../../lib/writer";
import type { Bound, Next } from "./fold";
import { ItemId, type Placed } from "./items";
import { Index, type Shelf } from "./index";
import { Ids } from "./ids";
import { Names } from "./names";
import type { Diff } from "../../../../../docs/spec/fields/kinds.yaml";

export function listIndex(
  entries: readonly Placed[],
  bound: Bound,
  next: Next,
  version: number,
  empty: ItemId,
): [Index, Ids[]] {
  const built = new Built(bound, next, version);
  for (const placed of entries) built.place(placed);
  built.close(empty);
  return [new Index(built.shelves), built.ids];
}

class Built {
  readonly shelves: Shelf[] = [];
  readonly ids: Ids[] = [];
  #entries: Placed[] = [];
  #bytes = 0;

  constructor(
    readonly bound: Bound,
    readonly next: Next,
    readonly version: number,
  ) {}

  place(placed: Placed): void {
    let size = Built.#spelled(placed, this.#entries[this.#entries.length - 1]);
    const count = Bytes.width(this.#entries.length + 1);
    if (this.#entries.length > 0 && 2 + count + this.#bytes + size > this.bound.bytes) {
      this.close(placed.id);
      size = Built.#spelled(placed, undefined);
    }
    this.#bytes += size;
    this.#entries.push(placed);
  }

  close(empty: ItemId): void {
    this.next.inc += 1;
    const entries = this.#entries;
    this.#entries = [];
    this.#bytes = 0;
    const number = this.next.inc;
    this.shelves.push({
      number,
      first: entries[0]?.id ?? empty,
      version: this.version,
      entries: entries.length,
    });
    this.ids.push(new Ids(number, entries));
  }

  static #spelled(placed: Placed, prev: Placed | undefined): number {
    const out = new Bytes();
    Ids.place(out, placed, prev, new Names(0, 1, undefined, true));
    return out.finish().length;
  }
}
