/** {@link Diff} */
import { LIMITS } from "../../lib/limits";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { readSlot, writeSlot } from "./codec";
import { ItemId } from "./items";
import type { Names } from "./names";
import type { Diff } from "../../../../../docs/spec/fields/kinds.yaml";

interface Counted {
  readonly first: ItemId;
  len: number;
}

/** {@link Diff} */
export class Dropped {
  readonly #runs: Counted[] = [];

  constructor(ids: Iterable<ItemId>) {
    for (const id of ids) {
      const run = this.#runs.at(-1);
      if (run?.first.author.order(id.author) === 0 && run.first.counter + run.len === id.counter)
        run.len += 1;
      else this.#runs.push({ first: id, len: 1 });
    }
  }

  get ids(): ItemId[] {
    return this.#runs.flatMap(({ first, len }) =>
      Array.from({ length: len }, (_, at) => new ItemId(first.author, first.counter + at)),
    );
  }

  map(change: (id: ItemId) => ItemId): Dropped {
    return new Dropped(this.ids.map(change));
  }

  write(out: Bytes, names: Names): void {
    out.count(this.#runs.length);
    for (const { first, len } of this.#runs) {
      writeSlot(out, first.author, names);
      out.i64(first.counter);
      out.u32(len);
    }
  }

  /** {@link Diff} */
  static decode(this: void, reader: Reader, names: Names): Dropped {
    const ids: ItemId[] = [];
    for (let left = reader.count(); left > 0; left -= 1) {
      const author = readSlot(reader, names);
      const first = reader.i64();
      const len = reader.u32();
      if (
        len === 0 ||
        len > LIMITS.arrayItems - ids.length ||
        !Number.isSafeInteger(first + len - 1)
      )
        reader.refuse("a drop's runs of an array's items");
      for (let at = 0; at < len; at++) ids.push(new ItemId(author, first + at));
    }
    return new Dropped(ids);
  }
}
