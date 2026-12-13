/** {@link FitsLaw} */
import type { Value } from "convex/values";

import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { type Kind, fieldKind, itemKind } from "./schema";
import { type Fields, valueEntries, valueObject } from "./values";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";

/** {@link FitsLaw} */
const ITEM_ID = 30;
const ID = 3 + 1 + 2 + ITEM_ID;
const PARENT = 2 + ITEM_ID - 9;

export const refuse = (message: string): never => {
  throw new EmbeddedInadmissibleError("limitExceeded", { message });
};

export function checkFits(kind: Kind, written: Value): void {
  let rendered = 0;
  const stack: [Value, Kind | undefined, boolean][] = [[written, kind, false]];
  for (;;) {
    const top = stack.pop();
    if (top === undefined) break;
    const [value, at, node] = top;
    if (Array.isArray(value)) {
      if (value.length > LIMITS.arrayItems)
        refuse(`Array length is too long (${value.length} > maximum length ${LIMITS.arrayItems})`);
      const item = at === undefined ? undefined : itemKind(at);
      const tree = at?.kind === "tree";
      for (const held of value) {
        const fields = valueObject(held);
        if (item?.kind === "map" && fields !== undefined) {
          let count = presentFields(fields);
          if (fields._id === undefined) {
            rendered += ID;
            count++;
          }
          if (count > LIMITS.objectFields) fieldsRefused(count);
        }
        stack.push([held, item, tree]);
      }
    } else {
      const fields = valueObject(value);
      if (fields !== undefined) {
        const entries = valueEntries(fields);
        if (entries.length > LIMITS.objectFields) fieldsRefused(entries.length);
        for (const [key, field] of entries)
          if (node && key === "parent" && typeof field === "number") rendered += PARENT;
          else stack.push([field, at === undefined ? undefined : fieldKind(at, key), false]);
      }
    }
  }
  checkSized(DocumentSize.value(written) + rendered);
}

export function checkText(text: string): void {
  checkSized(DocumentSize.value(text));
}

function checkSized(bytes: number): void {
  const refusal = DocumentSize.refusal(bytes);
  if (refusal !== undefined) refuse(refusal);
}

function fieldsRefused(count: number): never {
  return refuse(`Object has too many fields (${count} > maximum number ${LIMITS.objectFields})`);
}

function presentFields(fields: Fields): number {
  let count = 0;
  for (const key in fields) if (fields[key] !== undefined) count += 1;
  return count;
}
