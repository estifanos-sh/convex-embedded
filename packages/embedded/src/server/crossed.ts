import type { GenericValidator, Infer } from "convex/values";

import { record } from "../lib/record";
import { Paged } from "./paged";
import type { Transport } from "../../../../docs/spec/mutations/replay.yaml";

/**
 * {@link Transport}: `embeddedTransport` and a transport's answer as they cross a function call,
 * each list their validator declares {@link Paged}, so no count of rows, fields or records a call
 * carries fails it untyped past Convex's 8,192 items an array. What the validator holds as
 * `v.any()` (rows, arguments, a handler's value) goes as it is, its nesting unchanged.
 */
export class Crossed {
  static encode(this: void, validator: GenericValidator, value: unknown): unknown {
    return Crossed.#walk(validator, value, true);
  }

  static decode<V extends GenericValidator>(this: void, validator: V, value: unknown): Infer<V> {
    // The walk rebuilds, along the same validator, the value its encode paged; both ends are this
    // deployment's own code (the transport carries no validator Convex checks).
    return Crossed.#walk(validator, value, false) as Infer<V>;
  }

  static #walk(this: void, validator: GenericValidator, value: unknown, encode: boolean): unknown {
    switch (validator.kind) {
      case "array": {
        if (!Array.isArray(value)) return value;
        const { element } = validator;
        const plain = Crossed.#plain(element);
        if (encode)
          return Paged.encode(
            plain ? value : value.map((item) => Crossed.#walk(element, item, true)),
          );
        const items: unknown[] = [];
        for (const page of value)
          if (Array.isArray(page))
            for (const item of page) items.push(plain ? item : Crossed.#walk(element, item, false));
        return items;
      }
      case "object": {
        const fields = record(value);
        if (fields === undefined) return value;
        const out: Record<string, unknown> = {};
        for (const [key, item] of Object.entries(fields)) {
          const field = validator.fields[key];
          out[key] = field === undefined ? item : Crossed.#walk(field, item, encode);
        }
        return out;
      }
      case "record": {
        const fields = record(value);
        if (fields === undefined || Crossed.#plain(validator.value)) return value;
        const out: Record<string, unknown> = {};
        for (const [key, item] of Object.entries(fields))
          out[key] = Crossed.#walk(validator.value, item, encode);
        return out;
      }
      case "union": {
        const member = validator.members.find((each) => Crossed.#fits(each, value));
        return member === undefined ? value : Crossed.#walk(member, value, encode);
      }
      default:
        return value;
    }
  }

  /** Whether `validator` declares no list, so its values go as they are. */
  static #plain(this: void, validator: GenericValidator): boolean {
    switch (validator.kind) {
      case "array":
        return false;
      case "object":
        return Object.values(validator.fields).every((field) => Crossed.#plain(field));
      case "record":
        return Crossed.#plain(validator.value);
      case "union":
        return validator.members.every((member) => Crossed.#plain(member));
      default:
        return true;
    }
  }

  /** Whether `value` is one of `validator`'s, judged alike on its paged and its plain form. */
  static #fits(this: void, validator: GenericValidator, value: unknown): boolean {
    switch (validator.kind) {
      case "array":
        return Array.isArray(value);
      case "object": {
        const fields = record(value);
        if (fields === undefined) return false;
        for (const [key, item] of Object.entries(fields))
          if (item !== undefined && !(key in validator.fields)) return false;
        return Object.entries(validator.fields).every(
          ([key, field]) => field.isOptional === "optional" || fields[key] !== undefined,
        );
      }
      case "record":
        return record(value) !== undefined;
      case "union":
        return validator.members.some((member) => Crossed.#fits(member, value));
      case "literal":
        return value === validator.value;
      case "null":
        return value === null;
      case "string":
      case "id":
        return typeof value === "string";
      case "float64":
        return typeof value === "number";
      case "int64":
        return typeof value === "bigint";
      case "boolean":
        return typeof value === "boolean";
      case "bytes":
        return value instanceof ArrayBuffer;
      default:
        return true;
    }
  }
}
