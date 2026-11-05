import type { Value } from "convex/values";

import { Key } from "../../sequence/key";
import { type Kind, Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import { Compile } from "./compile";
import type { Faithful } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Faithful} */
export class Same {
  static value(this: void, kind: Kind, a: Value | undefined, b: Value | undefined): boolean {
    switch (kind.kind) {
      case "text":
        return (a ?? "") === (b ?? "");
      case "rich":
        return Compile.rich(a, b).length === 0;
      case "count":
        return Number(a ?? 0) === Number(b ?? 0);
      case "cell":
        return (a ?? null) === null ? (b ?? null) === null : Values.equal(a ?? null, b ?? null);
      case "set": {
        const members = (held: Value | undefined): Set<string> =>
          new Set((Array.isArray(held) ? held : []).map((member) => Key.text(member)));
        const [left, right] = [members(a), members(b)];
        return left.size === right.size && [...left].every((key) => right.has(key));
      }
      case "map": {
        const before = Values.object(a ?? {}) ?? {};
        const after = Values.object(b ?? {}) ?? {};
        return [...new Set([...Object.keys(before), ...Object.keys(after)])].every((key) => {
          const nested = Schema.field(kind, key);
          if (nested !== undefined) return Same.value(nested, before[key], after[key]);
          const [left, right] = [before[key], after[key]];
          return left === undefined || right === undefined
            ? left === right
            : Values.equal(left, right);
        });
      }
      case "list":
      case "tree":
        return Values.equal(Same.#plain(a ?? []), Same.#plain(b ?? []));
      case "value":
        return true;
    }
  }

  static #plain(this: void, value: Value): Value {
    if (Array.isArray(value)) return value.map((item) => Same.#plain(item));
    const fields = Values.object(value);
    if (fields === undefined) return value;
    return Object.fromEntries(
      Object.entries(fields).flatMap(([key, held]) =>
        key === "_id" || held === undefined ? [] : [[key, Same.#plain(held)]],
      ),
    );
  }
}
