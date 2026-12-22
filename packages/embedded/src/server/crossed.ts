import type { GenericValidator, Infer } from "convex/values";

import { record } from "../lib/record";
import { Paged } from "./paged";
import type { Analysis } from "../../../../docs/engineering/size.yaml";
import type { Transport } from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Transport}, {@link Analysis} */
export class Crossed<V extends GenericValidator> {
  #validator: V | undefined;

  constructor(private readonly validated: () => V) {}

  encode(value: unknown): unknown {
    return Crossed.#walk(this.#built, value, true);
  }

  decode(value: unknown): Infer<V> {
    return Crossed.#walk(this.#built, value, false) as Infer<V>;
  }

  get #built(): V {
    this.#validator ??= this.validated();
    return this.#validator;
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
