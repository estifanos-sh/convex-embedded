/** {@link FitsLaw} */
import type { Value } from "convex/values";

import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { type Kind, Schema } from "./schema";
import { type Fields, Values } from "./values";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";

/** {@link FitsLaw} */
const ITEM_ID = 30;
const ID = 3 + 1 + 2 + ITEM_ID;
const PARENT = 2 + ITEM_ID - 9;

export const refuse = (message: string): never => {
  throw new EmbeddedInadmissibleError("limitExceeded", { message });
};

export class Fits {
  static check(kind: Kind, written: Value): void {
    let rendered = 0;
    const stack: [Value, Kind | undefined, boolean][] = [[written, kind, false]];
    for (;;) {
      const top = stack.pop();
      if (top === undefined) break;
      const [value, at, node] = top;
      if (Array.isArray(value)) {
        if (value.length > LIMITS.arrayItems)
          refuse(
            `Array length is too long (${value.length} > maximum length ${LIMITS.arrayItems})`,
          );
        const item = at === undefined ? undefined : Schema.item(at);
        const tree = at?.kind === "tree";
        for (const held of value) {
          const fields = Values.object(held);
          if (item?.kind === "map" && fields !== undefined) {
            let count = Fits.#present(fields);
            if (fields._id === undefined) {
              rendered += ID;
              count++;
            }
            if (count > LIMITS.objectFields) Fits.#fields(count);
          }
          stack.push([held, item, tree]);
        }
      } else {
        const fields = Values.object(value);
        if (fields !== undefined) {
          const entries = Values.entries(fields);
          if (entries.length > LIMITS.objectFields) Fits.#fields(entries.length);
          for (const [key, field] of entries)
            if (node && key === "parent" && typeof field === "number") rendered += PARENT;
            else stack.push([field, at === undefined ? undefined : Schema.field(at, key), false]);
        }
      }
    }
    Fits.#sized(DocumentSize.value(written) + rendered);
  }

  static text(text: string): void {
    Fits.#sized(DocumentSize.value(text));
  }

  static #sized(bytes: number): void {
    const refusal = DocumentSize.refusal(bytes);
    if (refusal !== undefined) refuse(refusal);
  }

  static #fields(count: number): never {
    return refuse(`Object has too many fields (${count} > maximum number ${LIMITS.objectFields})`);
  }

  static #present(fields: Fields): number {
    let count = 0;
    for (const key in fields) if (fields[key] !== undefined) count += 1;
    return count;
  }
}
