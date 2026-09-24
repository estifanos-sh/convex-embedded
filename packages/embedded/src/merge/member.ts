import type { ValidatorJSON } from "convex/values";

import { Update } from "./frame.js";
import { refuse } from "./refusal.js";
import type { MergeValue } from "./value.js";

/**
 * A set field's declared member validator. The same law as the device store's `MemberSchema`
 * (`crates/storage/src/field/member.rs`): every member an update adds must match it.
 */
export class MemberSchema {
  readonly #validator: ValidatorJSON;

  constructor(validator: ValidatorJSON) {
    this.#validator = validator;
  }

  /** Refuses the whole update with `memberSchemaMismatch` when any member it adds does not match. */
  check(update: Uint8Array): void {
    for (const frame of Update.frames(Update.decode(update))) {
      for (const operation of frame.operations) {
        if (operation.type === "setAdd" && !admits(this.#validator, operation.value)) {
          refuse("memberSchemaMismatch");
        }
      }
    }
  }
}

function admits(validator: ValidatorJSON, value: MergeValue): boolean {
  if (value.kind === "container") return false;
  switch (validator.type) {
    case "any":
      return true;
    case "null":
    case "boolean":
    case "string":
    case "bytes":
      return value.kind === validator.type;
    case "id":
      return value.kind === "string";
    case "bigint":
      return value.kind === "bigint";
    case "number":
      return value.kind === "number" || value.kind === "bigint";
    case "literal":
      return literalEquals(validator.value, value);
    case "union":
      return validator.value.some((member) => admits(member, value));
    case "array":
      return value.kind === "array" && value.items.every((item) => admits(validator.value, item));
    case "record":
      return (
        value.kind === "object" &&
        value.entries.every((entry) => admits(validator.values.fieldType, entry.value))
      );
    case "object": {
      if (value.kind !== "object") return false;
      const fields = validator.value;
      return (
        value.entries.every((entry) => {
          const field = Object.hasOwn(fields, entry.key) ? fields[entry.key] : undefined;
          return field !== undefined && admits(field.fieldType, entry.value);
        }) &&
        Object.entries(fields).every(
          ([key, field]) => field.optional || value.entries.some((entry) => entry.key === key),
        )
      );
    }
    default:
      return false;
  }
}

function literalEquals(literal: unknown, value: MergeValue): boolean {
  switch (value.kind) {
    case "string":
    case "boolean":
      return literal === value.value;
    case "bigint":
      return typeof literal === "number" && String(literal) === value.value.toString();
    case "number": {
      if (typeof literal !== "number") return false;
      const view = new DataView(new ArrayBuffer(8));
      view.setFloat64(0, literal, false);
      return view.getBigUint64(0, false) === value.bits;
    }
    default:
      return false;
  }
}
