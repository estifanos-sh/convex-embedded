/**
 * A registered function's `args` or `returns` validator as Convex holds a call's arguments and its
 * value to it: the `exportArgs()` or `exportReturns()` JSON a deployment pushes, read back and
 * walked over the value, refused in convex-backend's words. An object admits no field its validator does not name and lacks none it requires, a
 * field holding `undefined` standing absent as `convexToJson` drops it; a function declaring no
 * validator admits anything.
 */
import { convexToJson, type Value } from "convex/values";

type Shape =
  | { readonly type: "any" | "null" | "boolean" | "string" | "bytes" | "commitTs" }
  | { readonly type: "id"; readonly tableName: string }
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

/** The table a hosted id's number names, or none. */
export type Owner = (id: string) => string | undefined;

/** Convex's order of an object's fields, its names being ASCII (`ConvexObject`, a `BTreeMap`). */
const fields = <T>(object: Readonly<Record<string, T>>): [string, T][] =>
  Object.entries(object)
    .filter(([, held]) => held !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));

export class Validator {
  readonly #shape: Shape | null;

  /** `owner` answers the table of an id, whose `v.id` Convex holds to its table; without one the
   * validator is the component's own, whose ids the oracle spells by their table's name. */
  constructor(
    exported: string,
    private readonly owner?: Owner,
  ) {
    this.#shape = JSON.parse(exported);
  }

  /** Convex's `ValidationError` of `value`, or nothing where Convex admits it (convex-backend
   * `common/src/schemas/validator.rs`, `check_value_internal`). */
  refusal(value: unknown): string | undefined {
    if (this.#shape === null) return undefined;
    return this.#walk(this.#shape, value === undefined ? null : value, []);
  }

  #walk(shape: Shape, value: unknown, path: readonly string[]): string | undefined {
    const context = path.length === 0 ? "" : `Path: ${path.join("")}`;
    const wrong = (): string =>
      `Value does not match validator.\n${context}\nValue: ${Validator.value(value)}\nValidator: ${Validator.#shown(shape)}`;
    switch (shape.type) {
      case "any":
        return undefined;
      case "null":
        return value === null ? undefined : wrong();
      case "boolean":
      case "string":
      case "number":
        return typeof value === shape.type ? undefined : wrong();
      case "id": {
        if (typeof value !== "string") return wrong();
        if (this.owner === undefined) return undefined;
        const table = this.owner(value);
        if (table === undefined) return wrong();
        if (table === shape.tableName) return undefined;
        const found = table.startsWith("_") ? "a system table" : `table \`${table}\``;
        return `Found ID "${value}" from ${found}, which does not match the table name in validator \`v.id("${shape.tableName}")\`.${context}`;
      }
      case "bytes":
        return value instanceof ArrayBuffer ? undefined : wrong();
      case "bigint":
      case "commitTs":
        return typeof value === "bigint" ? undefined : wrong();
      case "literal":
        return JSON.stringify(convexToJson(Validator.#held(value))) === JSON.stringify(shape.value)
          ? undefined
          : `\`${Validator.value(value)}\` does not match literal validator \`${Validator.#shown(shape)}\`.${context}`;
      case "array": {
        if (!Array.isArray(value)) return wrong();
        for (const [index, item] of value.entries()) {
          const refused = this.#walk(shape.value, item, [...path, `[${index}]`]);
          if (refused !== undefined) return refused;
        }
        return undefined;
      }
      case "object": {
        const object = decodeObject(value);
        if (object === undefined) return wrong();
        const shown = (): string =>
          `${context}\nObject: ${Validator.value(object)}\nValidator: ${Validator.#shown(shape)}`;
        for (const [key, field] of fields(shape.value)) {
          const held = Object.hasOwn(object, key) ? object[key] : undefined;
          if (held === undefined) {
            if (field.optional) continue;
            return `Object is missing the required field \`${key}\`. Consider wrapping the field validator in \`v.optional(...)\` if this is expected.\n${shown()}`;
          }
          const refused = this.#walk(field.fieldType, held, [...path, `.${key}`]);
          if (refused !== undefined) return refused;
        }
        for (const [key] of fields(object))
          if (!Object.hasOwn(shape.value, key))
            return `Object contains extra field \`${key}\` that is not in the validator.\n${shown()}`;
        return undefined;
      }
      case "record": {
        const object = decodeObject(value);
        if (object === undefined) return wrong();
        for (const [key, held] of fields(object)) {
          const refused =
            this.#walk(shape.keys, key, [...path, ".keys()"]) ??
            this.#walk(shape.values.fieldType, held, [...path, ".values()"]);
          if (refused !== undefined) return refused;
        }
        return undefined;
      }
      case "union": {
        const [only] = shape.value;
        if (shape.value.length === 1 && only !== undefined) return this.#walk(only, value, path);
        return shape.value.some((member) => this.#walk(member, value, path) === undefined)
          ? undefined
          : wrong();
      }
    }
  }

  static #held(this: void, value: unknown): Value {
    return Reflect.apply((held: Value) => held, undefined, [value]);
  }

  /** A value as convex-backend displays it (`value/src/lib.rs`, `Display for ConvexValue`). */
  static value(this: void, value: unknown): string {
    if (typeof value === "string") return JSON.stringify(value);
    if (typeof value === "number") return Validator.#float(value);
    if (value instanceof ArrayBuffer)
      return `b${JSON.stringify(Buffer.from(value).toString("base64"))}`;
    if (Array.isArray(value)) return `[${value.map(Validator.value).join(", ")}]`;
    const object = decodeObject(value);
    return object === undefined
      ? String(value)
      : `{${fields(object)
          .map(([key, held]) => `${key}: ${Validator.value(held)}`)
          .join(", ")}}`;
  }

  /** A float as Rust's `{:?}` writes it. */
  static #float(this: void, value: number): string {
    if (!Number.isFinite(value)) return String(value).replace("Infinity", "inf");
    if (Object.is(value, -0)) return "-0.0";
    const size = Math.abs(value);
    if (size !== 0 && (size >= 1e16 || size < 1e-5))
      return value.toExponential().replace("e+", "e");
    return Number.isInteger(value) ? `${value}.0` : String(value);
  }

  /** A validator as convex-backend displays it (`Display for Validator`). */
  static #shown(this: void, shape: Shape): string {
    const field = ({ fieldType, optional }: Field): string =>
      optional ? `v.optional(${Validator.#shown(fieldType)})` : Validator.#shown(fieldType);
    switch (shape.type) {
      case "id":
        return `v.id("${shape.tableName}")`;
      case "number":
        return "v.float64()";
      case "bigint":
        return "v.int64()";
      case "literal":
        return `v.literal(${typeof shape.value === "object" ? "<bigint>" : JSON.stringify(shape.value)})`;
      case "array":
        return `v.array(${Validator.#shown(shape.value)})`;
      case "record":
        return `v.record(${Validator.#shown(shape.keys)}, ${field(shape.values)})`;
      case "union":
        return `v.union(${shape.value.map(Validator.#shown).join(", ")})`;
      case "object":
        return `v.object({${fields(shape.value)
          .map(([key, held]) => `${key}: ${field(held)}`)
          .join(", ")}})`;
      case "any":
      case "null":
      case "boolean":
      case "string":
      case "bytes":
      case "commitTs":
        return `v.${shape.type}()`;
    }
  }
}
