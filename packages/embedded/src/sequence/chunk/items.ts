import type { Node } from "./node";
import { compare } from "../../lib/compare";
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Glossary } from "./codec";
import { type Names } from "./names";
import { type Run } from "./key";
import { Author } from "./author";
import { Rank } from "./rank";
import type { Slots } from "./slots";
import type { Opaque } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Ahead } from "../../../../../docs/spec/sync/peers.yaml";
import type { Holds, Last } from "../../../../../docs/spec/fields/merge.yaml";

export class ItemId {
  constructor(
    readonly author: Author,
    readonly counter: number,
  ) {}

  order(other: ItemId): number {
    return this.author.order(other.author) || compare(this.counter, other.counter);
  }

  get name(): string {
    return `${this.#who}:${this.author.minter}:${this.counter}`;
  }

  /** {@link Opaque} */
  get text(): string {
    return `${this.author.minter === "device" ? "d" : "p"}${this.#who}.${this.counter}`;
  }

  get #who(): string {
    const who = this.author.who;
    return typeof who === "number" ? `${who}` : `n${who.named}`;
  }

  static decode(text: string): ItemId | undefined {
    const spelled = /^([dp])(n?)(0|[1-9]\d*)\.(0|-?[1-9]\d*)$/u.exec(text);
    if (spelled === null) return undefined;
    const [, minter, name, who, counter] = spelled;
    const place = Number(who);
    const at = Number(counter);
    if (place > 0xffff_ffff || !Number.isSafeInteger(at)) return undefined;
    const writer = name === "n" ? { named: place } : place;
    const author = minter === "d" ? Author.device(writer) : Author.deployment(writer);
    return new ItemId(author, at);
  }

  resolved(names: readonly number[]): ItemId {
    return typeof this.author.who === "number"
      ? this
      : new ItemId(this.author.resolved(names), this.counter);
  }

  write(out: Bytes, names: Names): void {
    Glossary.slot(out, this.author, names);
    out.i64(this.counter);
  }

  static read(reader: Reader, names: Names): ItemId {
    const author = Glossary.readSlot(reader, names);
    return new ItemId(author, reader.i64());
  }
}

/** {@link Holds} */
export interface Item {
  readonly id: ItemId;
  value: Value;
  keyed?: Slots;
}

export function writeItem(out: Bytes, item: Item, names: Names): void {
  item.id.write(out, names);
  out.value(item.value);
}

export function readItem(reader: Reader, names: Names): Item {
  const id = ItemId.read(reader, names);
  return { id, value: reader.value() };
}

/** {@link Last} */
export interface Placed {
  readonly id: ItemId;
  readonly run: Run;
  readonly off: number;
  readonly node: Node | undefined;
  readonly floor?: Rank;
}

export type Hung =
  | { readonly kind: "list" }
  | { readonly kind: "root" }
  | { readonly kind: "under"; readonly id: ItemId };

/** {@link Ahead} */
export type Then =
  | { readonly kind: "drop" }
  | { readonly kind: "move"; readonly run: Run; readonly off: number; readonly parent: Hung };

export interface Kept {
  readonly id: ItemId;
  readonly after: Then;
  readonly rank?: Rank;
}

/** {@link Last} */
export interface Assigned {
  readonly id: ItemId;
  readonly key: string;
  readonly rank: Rank;
}
