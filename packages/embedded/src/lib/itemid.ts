import type { Value } from "convex/values";

import type { Kind } from "../sequence/schema";
import { valueField } from "../sequence/values";
import type { Opaque } from "../../../../docs/spec/fields/kinds.yaml";
import type { Born } from "../../../../docs/spec/fields/merge.yaml";

const DICTIONARY = 2 ** 31;

/** {@link Opaque} */
export class ItemId {
  constructor(
    readonly minter: "d" | "p",
    readonly named: boolean,
    readonly who: number,
    readonly counter: number,
  ) {}

  get text(): string {
    return `${this.minter}${this.named ? "n" : ""}${this.who}.${this.counter}`;
  }

  static decode(this: void, text: string): ItemId | undefined {
    const spelled = /^([dp])(n?)(0|[1-9]\d*)\.(0|-?[1-9]\d*)$/u.exec(text);
    if (spelled === null) return undefined;
    const [, minter, name, who, counter] = spelled;
    const place = Number(who);
    const at = Number(counter);
    if (place > 0xffff_ffff || !Number.isSafeInteger(at)) return undefined;
    return new ItemId(minter === "d" ? "d" : "p", name === "n", place, at);
  }

  /** {@link Born} */
  static reserved(this: void, kind: Kind, value: Value): number {
    if (kind.kind === "map")
      return kind.fields.reduce((index, [key, inner]) => {
        const held = valueField(value, key);
        return held === undefined ? index : Math.max(index, ItemId.reserved(inner, held));
      }, 0);
    if ((kind.kind !== "list" && kind.kind !== "tree") || !Array.isArray(value)) return 0;
    return value.reduce<number>((index, item) => {
      const named = valueField(item, "_id");
      const id = typeof named === "string" ? ItemId.decode(named) : undefined;
      const own = id === undefined || id.named || id.who + 1 >= DICTIONARY ? 0 : id.who + 1;
      return Math.max(index, own, ItemId.reserved(kind.item, item));
    }, 0);
  }
}
