/**
 * A registered function's `args` or `returns` validator as Convex holds a call's arguments and its
 * value to it: the `exportArgs()` or `exportReturns()` JSON a deployment pushes, read back and
 * walked over the value. An object admits no field its validator does not name and lacks none it requires, a
 * field holding `undefined` standing absent as `convexToJson` drops it; a function declaring no
 * validator admits anything.
 */
import { convexToJson } from "convex/values";

type Shape =
  | { readonly type: "any" | "null" | "boolean" | "string" | "bytes" | "id" | "commitTs" }
  | { readonly type: "number" | "bigint" }
  | { readonly type: "literal"; readonly value: unknown }
  | { readonly type: "array"; readonly value: Shape }
  | { readonly type: "object"; readonly value: Readonly<Record<string, Field>> }
  | { readonly type: "record"; readonly keys: Shape; readonly values: Field }
  | { readonly type: "union"; readonly value: readonly Shape[] };

interface Field {
  readonly fieldType: Shape;
  readonly optional: boolean;
}

const decodeObject = (value: unknown): Readonly<Record<string, unknown>> | undefined =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

export class Validator {
  readonly #shape: Shape | null;

  constructor(exported: string) {
    this.#shape = JSON.parse(exported);
  }

  /** Where `value` breaks the validator, or nothing where Convex admits it. */
  refusal(value: unknown): string | undefined {
    if (this.#shape === null) return undefined;
    return Validator.#walk(this.#shape, value === undefined ? null : value, "");
  }

  static #walk(shape: Shape, value: unknown, at: string): string | undefined {
    const wrong = (): string =>
      `${at === "" ? "the value" : at} is ${JSON.stringify(Validator.#spelled(value))?.slice(0, 120)}, not ${shape.type}`;
    switch (shape.type) {
      case "any":
        return undefined;
      case "null":
        return value === null ? undefined : wrong();
      case "boolean":
        return typeof value === "boolean" ? undefined : wrong();
      case "string":
      case "id":
        return typeof value === "string" ? undefined : wrong();
      case "bytes":
        return value instanceof ArrayBuffer ? undefined : wrong();
      case "number":
        return typeof value === "number" ? undefined : wrong();
      case "bigint":
      case "commitTs":
        return typeof value === "bigint" ? undefined : wrong();
      case "literal":
        return JSON.stringify(Validator.#spelled(value)) === JSON.stringify(shape.value)
          ? undefined
          : wrong();
      case "array": {
        if (!Array.isArray(value)) return wrong();
        for (const [index, item] of value.entries()) {
          const refused = Validator.#walk(shape.value, item, `${at}[${index}]`);
          if (refused !== undefined) return refused;
        }
        return undefined;
      }
      case "object": {
        const object = decodeObject(value);
        if (object === undefined) return wrong();
        for (const [key, held] of Object.entries(object))
          if (held !== undefined && !(key in shape.value))
            return `${at === "" ? "the value" : at} holds ${key}, which its validator does not name`;
        for (const [key, field] of Object.entries(shape.value)) {
          const held = object[key];
          if (held === undefined) {
            if (!field.optional) return `${at}.${key} is missing`;
            continue;
          }
          const refused = Validator.#walk(field.fieldType, held, `${at}.${key}`);
          if (refused !== undefined) return refused;
        }
        return undefined;
      }
      case "record": {
        const object = decodeObject(value);
        if (object === undefined) return wrong();
        for (const [key, held] of Object.entries(object)) {
          if (held === undefined) continue;
          const refused =
            Validator.#walk(shape.keys, key, `${at} key ${key}`) ??
            Validator.#walk(shape.values.fieldType, held, `${at}.${key}`);
          if (refused !== undefined) return refused;
        }
        return undefined;
      }
      case "union": {
        let nearest: { named: number; refused: string } | undefined;
        const object = decodeObject(value);
        for (const member of shape.value) {
          const refused = Validator.#walk(member, value, at);
          if (refused === undefined) return undefined;
          const named =
            member.type === "object" && object !== undefined
              ? Object.keys(object).filter((key) => key in member.value).length
              : -1;
          if (nearest === undefined || named > nearest.named) nearest = { named, refused };
        }
        return `${at === "" ? "the value" : at} matches no member of its union, the nearest: ${nearest?.refused ?? "none"}`;
      }
    }
  }

  static #spelled(value: unknown): unknown {
    if (typeof value === "bigint") return convexToJson(value);
    if (value instanceof ArrayBuffer) return { $bytes: value.byteLength };
    return value;
  }
}
