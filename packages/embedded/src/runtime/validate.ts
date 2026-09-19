import { convexToJson, jsonToConvex } from "convex/values";
import type {
  GenericValidator,
  ObjectFieldType,
  PropertyValidators,
  RecordKeyValidatorJSON,
  ValidatorJSON,
} from "convex/values";
import { errorMessage } from "../lib/error";
import { assertValueWalk, equals, checked, plain } from "./codec";
import { commitTsPlaceholder } from "./pending";
import { owner } from "./doc";

export function validateValue(value: unknown, validator: GenericValidator, path: string): void {
  raise(checkJson(value, validatorJson(validator), path));
}

export function validateJson(value: unknown, validator: ValidatorJSON, path: string): void {
  raise(checkJson(value, validator, path));
}

function raise(message: string | undefined): void {
  if (message !== undefined) throw new Error(message);
}

/** The wire form of a `v.*` validator, as Convex's own `exportArgs` would print it. */
export function validatorJson(validator: GenericValidator): ValidatorJSON {
  switch (validator.kind) {
    case "id":
      return { type: "id", tableName: validator.tableName };
    case "float64":
      return { type: "number" };
    case "int64":
      return { type: "bigint" };
    case "literal":
      return { type: "literal", value: convexToJson(validator.value) };
    case "array":
      return { type: "array", value: validatorJson(validator.element) };
    case "object":
      return { type: "object", value: fieldsJson(validator.fields) };
    case "record":
      // Convex's JSON type names string, id, and union keys, but `v.record` also prints the
      // literal keys its validators accept; the checker reads keys as any validator.
      return {
        type: "record",
        keys: validatorJson(validator.key) as RecordKeyValidatorJSON,
        values: { fieldType: validatorJson(validator.value), optional: false },
      };
    case "union":
      return { type: "union", value: validator.members.map(validatorJson) };
    default:
      return { type: validator.kind };
  }
}

export function fieldsJson(fields: PropertyValidators): Record<string, ObjectFieldType> {
  return Object.fromEntries(
    Object.entries(fields).map(([name, field]) => [
      name,
      { fieldType: validatorJson(field), optional: field.isOptional === "optional" },
    ]),
  );
}

function checkJson<Type extends ValidatorJSON["type"]>(
  value: unknown,
  validator: Extract<ValidatorJSON, { type: Type }>,
  path: string,
): string | undefined {
  if (value === undefined) return absentError(path);
  const check: JsonValidatorHandlers[Type] = checkJsonByType[validator.type];
  return check(value, validator, path);
}

type JsonValidatorHandlers = {
  [K in ValidatorJSON["type"]]: (
    value: unknown,
    validator: Extract<ValidatorJSON, { type: K }>,
    path: string,
  ) => string | undefined;
};

const checkJsonByType: JsonValidatorHandlers = {
  any: (value, _validator, path) => checkAnyValue(value, path),
  string: (value, _validator, path) =>
    typeof value === "string" ? undefined : `${path} must be a string${received(value)}`,
  number: (value, _validator, path) =>
    typeof value === "number" ? undefined : `${path} must be a number${received(value)}`,
  bigint: (value, _validator, path) =>
    typeof value === "bigint" ? undefined : `${path} must be an int64${received(value)}`,
  commitTs: (value, _validator, path) =>
    typeof value === "bigint" || value === commitTsPlaceholder
      ? undefined
      : `${path} must be a commit timestamp${received(value)}`,
  boolean: (value, _validator, path) =>
    typeof value === "boolean" ? undefined : `${path} must be a boolean${received(value)}`,
  bytes: (value, _validator, path) =>
    value instanceof ArrayBuffer ? undefined : `${path} must be bytes${received(value)}`,
  null: (value, _validator, path) =>
    value === null ? undefined : `${path} must be null${received(value)}`,
  id(value, validator, path) {
    if (typeof value !== "string") return `${path} must be an id${received(value)}`;
    if (owner(value) !== validator.tableName) {
      return formatIdTableError(path, validator.tableName, value);
    }
    return undefined;
  },
  literal(value, validator, path) {
    return equals(value, jsonToConvex(validator.value))
      ? undefined
      : `${path} must be the literal value${received(value)}`;
  },
  array(value, validator, path) {
    return checkArray(value, validator.value, path, checkJson);
  },
  object(value, validator, path) {
    const fields = plain(value);
    return fields === undefined
      ? checkRecordObject(value, path)
      : checkJsonFields(fields, validator.value, path);
  },
  record(value, validator, path) {
    return checkRecord(value, validator.keys, validator.values.fieldType, path, checkJson);
  },
  union(value, validator, path) {
    for (const member of validator.value) {
      if (checkJson(value, member, path) === undefined) return undefined;
    }
    return `${path} does not match any union member${received(value)}`;
  },
};

function checkArray<Validator>(
  value: unknown,
  element: Validator,
  path: string,
  check: (value: unknown, validator: Validator, path: string) => string | undefined,
): string | undefined {
  if (!Array.isArray(value)) return `${path} must be an array${received(value)}`;
  for (const [i, entry] of value.entries()) {
    const error = check(entry, element, `${path}[${i}]`);
    if (error !== undefined) return error;
  }
  return undefined;
}

function checkRecord<Validator>(
  value: unknown,
  keys: Validator,
  values: Validator,
  path: string,
  check: (value: unknown, validator: Validator, path: string) => string | undefined,
): string | undefined {
  const fields = plain(value);
  if (fields === undefined) return checkRecordObject(value, path);
  for (const [key, entry] of Object.entries(fields)) {
    const nameError = recordKeyError(key, path);
    if (nameError !== undefined) return nameError;
    const keyError = check(key, keys, `${path}.${key} key`);
    if (keyError !== undefined) return keyError;
    const error = check(entry, values, `${path}.${key}`);
    if (error !== undefined) return error;
  }
  return undefined;
}

function formatIdTableError(path: string, tableName: string, value: string): string {
  return `${path} must be an id for table ${tableName}; received ${JSON.stringify(value)}. If this came from stale local browser data, clear local data for this origin, including OPFS/storage buckets. Clearing only localStorage does not reset the embedded database.`;
}

function checkJsonFields(
  value: Record<string, unknown>,
  fields: Extract<ValidatorJSON, { type: "object" }>["value"],
  path: string,
): string | undefined {
  for (const key of Object.keys(value)) {
    if (!Object.hasOwn(fields, key)) return `${path}.${key} is not a declared field`;
  }
  for (const [key, field] of Object.entries(fields)) {
    if (value[key] === undefined && field.optional) continue;
    const error = checkJson(value[key], field.fieldType, `${path}.${key}`);
    if (error !== undefined) return error;
  }
  return undefined;
}

function checkAnyValue(value: unknown, path: string): string | undefined {
  if (checked(value) !== undefined) return undefined;
  try {
    assertValueWalk(value, path);
    return undefined;
  } catch (error) {
    return errorMessage(error);
  }
}

function checkRecordObject(value: unknown, path: string): string | undefined {
  return plain(value) ? undefined : `${path} must be an object${received(value)}`;
}

function recordKeyError(key: string, path: string): string | undefined {
  if (key.length === 0) return `${path}: record keys must be nonempty`;
  if (key.startsWith("$")) return `${path}: record key "${key}" starts with a reserved '$'`;
  if (key.startsWith("_")) return `${path}: record key "${key}" starts with a reserved '_'`;
  for (let i = 0; i < key.length; i += 1) {
    const code = key.charCodeAt(i);
    if (code < 32 || code >= 127) {
      return `${path}: record key "${key}" must contain only non-control ASCII characters`;
    }
  }
  return undefined;
}

function absentError(path: string): string {
  return `${path} is required but absent`;
}

function received(value: unknown): string {
  return `; received ${describeType(value)}`;
}

function describeType(value: unknown): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return "an array";
  if (value instanceof ArrayBuffer) return "bytes";
  const kind = typeof value;
  return kind === "object" ? "an object" : `a ${kind}`;
}
