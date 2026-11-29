/**
 * Whether a field's written value fits a Convex document's bounds as it will render
 * ({@link FitsLaw}): its size at most `documentBytes` as Convex measures a document
 * (`DocumentSize`), each object at most `objectFields` fields and each array at most `arrayItems`
 * items, refused in Convex's words. A list item or tree node the write places renders with the
 * `_id` it mints, which counts where the written value leaves it out, and a node naming its parent
 * by its index in the write renders that parent's `_id`. The counts are walked without recursion
 * and refused at the first crossed; the size is the whole value's, as Convex refuses it. A field's
 * lists and trees together place at most `arrayItems` items ({@link Items}), counted in the same
 * walk. `crates/sequence/src/fits.rs` measures the same.
 */
import type { Value } from "convex/values";

import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { type Kind, Schema } from "./schema";
import { type Fields, Values } from "./values";
import type { Fits as FitsLaw, Items } from "../../../../docs/spec/runtime/limits/fields.yaml";

/** The most characters of an item id (`ItemId.text`): a minter, `n`, a u32 index or place of ten
 * digits, a dot and a signed counter within 2^53 − 1 (a sign and 16 digits). The writer's index and the counter
 * are fixed at commit, after this walk, so the bound stands for the text ({@link FitsLaw}). */
const ITEM_ID = 30;
/** What a minted `_id` adds to an item's object: `"_id"`, its separator, and the id's text between a marker and a terminator. */
const ID = 3 + 1 + 2 + ITEM_ID;
/** What a node's `parent` renders beyond the index the write names it by: the parent's `_id` in place of a number. */
const PARENT = 2 + ITEM_ID - 9;

export const refuse = (message: string): never => {
  throw new EmbeddedInadmissibleError("limitExceeded", { message });
};

export class Fits {
  /** Refuses `written` past a bound, `limitExceeded`, naming the bound. */
  static check(kind: Kind, written: Value): void {
    let rendered = 0;
    let placed = 0;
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
        if (tree || at?.kind === "list") {
          placed += value.length;
          if (placed > LIMITS.arrayItems)
            refuse(`a field holds more than ${LIMITS.arrayItems} list items and tree nodes`);
        }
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

  /** Refuses a plain text past the document bound, as `check` refuses it. */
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

  /** How many of an object's fields are present. */
  static #present(fields: Fields): number {
    let count = 0;
    for (const key in fields) if (fields[key] !== undefined) count += 1;
    return count;
  }
}
