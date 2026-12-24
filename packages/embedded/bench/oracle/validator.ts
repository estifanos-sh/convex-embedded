/**
 * A registered function's `args` or `returns` validator as Convex holds a call's arguments and its
 * value to it: the `exportArgs()` or `exportReturns()` JSON a deployment pushes, read back and
 * walked over the value, refused in convex-backend's words. An object admits no field its validator does not name and lacks none it requires, a
 * field holding `undefined` standing absent as `convexToJson` drops it; a function declaring no
 * validator admits anything.
 */
import { convexToJson, jsonToConvex, type ValidatorJSON, type Value } from "convex/values";

import { sortedFields, validatorText, valueText } from "../../src/client/shown";
import { ApplicationError } from "../../src/lib/error";

const decodeObject = (value: unknown): Readonly<Record<string, unknown>> | undefined =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

/** The table a hosted id's number names, or none. */
export type Owner = (id: string) => string | undefined;

export class Validator {
  readonly #shape: ValidatorJSON | null;

  /** Each table's validator as the schema's pushed JSON declares it (`schema.export()`). */
  static tables(this: void, schema: object, owner: Owner): ReadonlyMap<string, Validator> {
    // convex-js keeps `export` out of its types, for the CLI alone.
    const pushed: unknown = Reflect.apply(Reflect.get(schema, "export"), schema, []);
    const { tables }: { tables: readonly { tableName: string; documentType: unknown }[] } =
      JSON.parse(String(pushed));
    return new Map(
      tables.map(({ tableName, documentType }) => [
        tableName,
        new Validator(JSON.stringify(documentType), owner),
      ]),
    );
  }

  /** `owner` answers the table of an id, whose `v.id` Convex holds to its table; without one the
   * validator is the component's own, whose ids the oracle spells by their table's name. */
  constructor(
    exported: string,
    private readonly owner?: Owner,
  ) {
    this.#shape = JSON.parse(exported);
    if (this.#shape !== null) Validator.#pushed(this.#shape);
  }

  /** Refuses, as the deployment refuses its push, a validator declaring a literal of no finite
   * number. */
  static #pushed(this: void, shape: ValidatorJSON): void {
    switch (shape.type) {
      case "literal": {
        const value = jsonToConvex(shape.value);
        if (typeof value === "number" && !Number.isFinite(value))
          throw new ApplicationError(
            "Infinite or NaN values are not supported in literal validators.",
          );
        return;
      }
      case "array":
        Validator.#pushed(shape.value);
        return;
      case "object":
        for (const { fieldType } of Object.values(shape.value)) Validator.#pushed(fieldType);
        return;
      case "record":
        Validator.#pushed(shape.values.fieldType);
        return;
      case "union":
        for (const member of shape.value) Validator.#pushed(member);
        return;
      case "function":
        if (shape.args !== undefined) Validator.#pushed(shape.args);
        if (shape.returns !== undefined) Validator.#pushed(shape.returns);
    }
  }

  /** Whether it holds nothing to a shape, so Convex parses none of its size on each call. */
  get shapeless(): boolean {
    const shape = this.#shape;
    if (shape?.type !== "object") return shape === null || shape.type === "any";
    return Object.values(shape.value).every(({ fieldType }) => fieldType.type === "any");
  }

  /** Convex's `ValidationError` of `value`, or nothing where Convex admits it (convex-backend
   * `common/src/schemas/validator.rs`, `check_value_internal`). */
  refusal(value: unknown): string | undefined {
    if (this.#shape === null) return undefined;
    return this.#walk(this.#shape, value === undefined ? null : value, []);
  }

  #walk(shape: ValidatorJSON, value: unknown, path: readonly string[]): string | undefined {
    const context = path.length === 0 ? "" : `Path: ${path.join("")}`;
    const wrong = (): string =>
      `Value does not match validator.\n${context}\nValue: ${valueText(value)}\nValidator: ${validatorText(shape)}`;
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
          : `\`${valueText(value)}\` does not match literal validator \`${validatorText(shape)}\`.${context}`;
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
          `${context}\nObject: ${valueText(object)}\nValidator: ${validatorText(shape)}`;
        for (const [key, field] of sortedFields(shape.value)) {
          const held = Object.hasOwn(object, key) ? object[key] : undefined;
          if (held === undefined) {
            if (field.optional) continue;
            return `Object is missing the required field \`${key}\`. Consider wrapping the field validator in \`v.optional(...)\` if this is expected.\n${shown()}`;
          }
          const refused = this.#walk(field.fieldType, held, [...path, `.${key}`]);
          if (refused !== undefined) return refused;
        }
        for (const [key] of sortedFields(object))
          if (!Object.hasOwn(shape.value, key))
            return `Object contains extra field \`${key}\` that is not in the validator.\n${shown()}`;
        return undefined;
      }
      case "record": {
        const object = decodeObject(value);
        if (object === undefined) return wrong();
        for (const [key, held] of sortedFields(object)) {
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
}
