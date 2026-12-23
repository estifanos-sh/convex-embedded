import type { ValidatorJSON } from "convex/values";
import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { commitTsPlaceholder } from "../lib/commit";
import { sortedFields, validatorText, valueText } from "./shown";
import { Value } from "./value";
import { Minted } from "../lib/minted";
import { TableNumber } from "../lib/table";
import type { Convex } from "../../../../docs/spec/errors/names.yaml";
import type { Handle } from "../../../../docs/spec/errors/codes.yaml";
import type { Sorted, Validated } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Sorted} */
const MAX_COMMIT_TS = 2n ** 63n - 1n;

/** {@link Validated} */
export interface HostedIds {
  holds(table: string, id: string): boolean;
}

/** {@link Convex} */
export const worded = {
  argument: (words: string) => `ArgumentValidationError: ${words}`,
  returned: (words: string) => `ReturnsValidationError: ${words}`,
  document: (table: string) => (words: string) =>
    `Failed to insert or update a document in table "${table}" because it does not match the schema: ${words}`,
};

/** {@link Validated} */
export function validateJson(
  value: unknown,
  validator: ValidatorJSON,
  said: (words: string) => string,
  ids: HostedIds,
  path = "",
): void {
  const fault = check(value, validator, new Trail(path, ids));
  if (fault !== undefined) throw new EmbeddedInvalidArgumentError(said(fault()), true);
}

/** {@link Validated} */
type Fault = () => string;

/** {@link Validated} */
const UNSAID: Fault = () => "";

/** {@link Validated} */
class Trail {
  readonly steps: string[] = [];
  /** {@link Validated} */
  #silent = 0;

  constructor(
    private readonly root: string,
    readonly ids: HostedIds,
  ) {}

  /** {@link Validated} */
  get at(): string {
    return this.root + this.steps.join("");
  }

  /** {@link Validated} */
  fault(words: (path: string) => string): Fault {
    if (this.#silent > 0) return UNSAID;
    const { at } = this;
    return () => words(at === "" ? "" : `Path: ${at}`);
  }

  /** {@link Validated} */
  some(value: unknown, members: readonly ValidatorJSON[]): boolean {
    this.#silent += 1;
    const held = members.some((member) => check(value, member, this) === undefined);
    this.#silent -= 1;
    return held;
  }

  /** {@link Validated} */
  under(
    before: string,
    step: string | number,
    after: string,
    value: unknown,
    validator: ValidatorJSON,
  ): Fault | undefined {
    this.steps.push(before, String(step), after);
    const fault = check(value, validator, this);
    this.steps.length -= 3;
    return fault;
  }

  /** {@link Validated} */
  wrong(value: unknown, validator: ValidatorJSON): Fault {
    return this.fault(
      (path) =>
        `Value does not match validator.\n${path}\nValue: ${valueText(value)}\nValidator: ${validatorText(validator)}`,
    );
  }

  /** {@link Validated} */
  fields(what: string, object: Record<string, unknown>, validator: ValidatorJSON): Fault {
    return this.fault(
      (path) =>
        `${what}\n${path}\nObject: ${valueText(object)}\nValidator: ${validatorText(validator)}`,
    );
  }
}

function check(value: unknown, validator: ValidatorJSON, path: Trail): Fault | undefined {
  if (value === undefined) return path.wrong(value, validator);
  switch (validator.type) {
    case "any":
      try {
        Value.verify(value, `value${path.at}`);
        return undefined;
      } catch (error) {
        return () => errorMessage(error);
      }
    case "string":
    case "number":
    case "boolean":
      return typeof value === validator.type ? undefined : path.wrong(value, validator);
    // docs/spec/runtime/client.yaml, Validated
    case "bigint":
    case "commitTs":
      return typeof value === "bigint" || value === commitTsPlaceholder
        ? undefined
        : path.wrong(value, validator);
    case "bytes":
      return value instanceof ArrayBuffer ? undefined : path.wrong(value, validator);
    case "null":
      return value === null ? undefined : path.wrong(value, validator);
    case "function":
      return typeof value === "string" && handle(value) ? undefined : path.wrong(value, validator);
    case "id": {
      if (typeof value !== "string") return path.wrong(value, validator);
      const minted = Minted.owner(value);
      // docs/spec/runtime/client.yaml, Validated
      if (minted !== undefined && minted !== validator.tableName) {
        const found = minted.startsWith("_") ? "a system table" : `table \`${minted}\``;
        return path.fault(
          (at) =>
            `Found ID "${value}" from ${found}, which does not match the table name in validator \`v.id("${validator.tableName}")\`.${at}`,
        );
      }
      return path.ids.holds(validator.tableName, value) ? undefined : path.wrong(value, validator);
    }
    case "literal":
      return Value.equal(
        value === commitTsPlaceholder ? MAX_COMMIT_TS : value,
        Value.convex(validator.value),
      )
        ? undefined
        : path.fault(
            (at) =>
              `\`${valueText(value)}\` does not match literal validator \`${validatorText(validator)}\`.${at}`,
          );
    case "array": {
      if (!Array.isArray(value)) return path.wrong(value, validator);
      for (let i = 0; i < value.length; i += 1) {
        const fault = path.under("[", i, "]", i in value ? value[i] : null, validator.value);
        if (fault !== undefined) return fault;
      }
      return undefined;
    }
    case "object": {
      const fields = Value.plain(value);
      if (fields === undefined) return path.wrong(value, validator);
      // docs/spec/runtime/client.yaml, Validated
      let refusal: Refusal | undefined;
      for (const key in validator.value) {
        if (refusal !== undefined && refusal.key < key) continue;
        const { fieldType, optional } = validator.value[key];
        const held = Object.hasOwn(fields, key) ? fields[key] : undefined;
        if (held === undefined) {
          if (!optional)
            refusal = {
              key,
              fault: path.fields(
                `Object is missing the required field \`${key}\`. Consider wrapping the field validator in \`v.optional(...)\` if this is expected.`,
                fields,
                validator,
              ),
            };
          continue;
        }
        const fault = path.under(".", key, "", held, fieldType);
        if (fault !== undefined) refusal = { key, fault };
      }
      if (refusal !== undefined) return refusal.fault;
      let extra: string | undefined;
      for (const key in fields)
        if (
          fields[key] !== undefined &&
          !Object.hasOwn(validator.value, key) &&
          (extra === undefined || key < extra)
        )
          extra = key;
      return extra === undefined
        ? undefined
        : path.fields(
            `Object contains extra field \`${extra}\` that is not in the validator.`,
            fields,
            validator,
          );
    }
    case "record": {
      const fields = Value.plain(value);
      if (fields === undefined) return path.wrong(value, validator);
      for (const [key, entry] of sortedFields(fields)) {
        const fault =
          path.under(".", "keys", "()", key, validator.keys) ??
          path.under(".", "values", "()", entry, validator.values.fieldType);
        if (fault !== undefined) return fault;
      }
      return undefined;
    }
    case "union": {
      const [only] = validator.value;
      if (validator.value.length === 1 && only !== undefined) return check(value, only, path);
      return path.some(value, validator.value) ? undefined : path.wrong(value, validator);
    }
  }
}

/** {@link Validated} */
interface Refusal {
  readonly key: string;
  readonly fault: Fault;
}

/** {@link Handle} */
function handle(text: string): boolean {
  if (!text.startsWith("function://")) return false;
  const [id = ""] = text.slice("function://".length).split("#", 1);
  return TableNumber.decode(id) !== undefined;
}
