import { jsonToConvex } from "convex/values";
import type { GenericValidator, PropertyValidators, ValidatorJSON } from "convex/values";
import { errorMessage } from "../lib/error";
import { assertValueWalk, equals, checked, plain } from "./codec";
import { commitTsPlaceholder } from "./pending";
import { owner } from "./doc";

export function validateFields(
  value: Record<string, unknown>,
  fields: PropertyValidators,
  path: string,
): void {
  raise(checkFields(value, fields, path));
}

export function validateValue(value: unknown, validator: GenericValidator, path: string): void {
  raise(checkValue(value, validator, path));
}

export function validateJson(value: unknown, validator: ValidatorJSON, path: string): void {
  raise(checkJson(value, validator, path));
}

function raise(message: string | undefined): void {
  if (message !== undefined) throw new Error(message);
}

function checkFields(
  value: Record<string, unknown>,
  fields: PropertyValidators,
  path: string,
): string | undefined {
  for (const key of Object.keys(value)) {
    if (!Object.hasOwn(fields, key)) return `${path}.${key} is not a declared field`;
  }
  for (const [key, validator] of Object.entries(fields)) {
    const error = checkValue(value[key], validator, `${path}.${key}`);
    if (error !== undefined) return error;
  }
  return undefined;
}

function checkValue<Kind extends GenericValidator["kind"]>(
  value: unknown,
  validator: Extract<GenericValidator, { kind: Kind }>,
  path: string,
): string | undefined {
  if (optional(validator) && value === undefined) return undefined;
  if (value === undefined) return absentError(path);
  const check: RuntimeValidatorHandlers[Kind] = checkValueByKind[validator.kind];
  return check(value, validator, path);
}

type RuntimeValidatorHandlers = {
  [K in GenericValidator["kind"]]: (
    value: unknown,
    validator: Extract<GenericValidator, { kind: K }>,
    path: string,
  ) => string | undefined;
};

const scalarChecks = {
  any: (value, _validator, path) => {
    return checkAnyValue(value, path);
  },
  string: (value, _validator, path) => {
    return typeof value === "string" ? undefined : `${path} must be a string${received(value)}`;
  },
  float64: (value, _validator, path) => {
    return typeof value === "number" ? undefined : `${path} must be a number${received(value)}`;
  },
  int64: (value, _validator, path) => {
    return typeof value === "bigint" ? undefined : `${path} must be an int64${received(value)}`;
  },
  commitTs: (value, _validator, path) => {
    return typeof value === "bigint" || value === commitTsPlaceholder
      ? undefined
      : `${path} must be a commit timestamp${received(value)}`;
  },
  boolean: (value, _validator, path) => {
    return typeof value === "boolean" ? undefined : `${path} must be a boolean${received(value)}`;
  },
  bytes: (value, _validator, path) => {
    return value instanceof ArrayBuffer ? undefined : `${path} must be bytes${received(value)}`;
  },
  null: (value, _validator, path) => {
    return value === null ? undefined : `${path} must be null${received(value)}`;
  },
} satisfies Record<
  string,
  (value: unknown, validator: unknown, path: string) => string | undefined
>;

const checkValueByKind: RuntimeValidatorHandlers = {
  ...scalarChecks,
  id(value, validator, path) {
    if (typeof value !== "string") return `${path} must be an id${received(value)}`;
    if (validator.tableName && owner(value) !== validator.tableName) {
      return formatIdTableError(path, validator.tableName, value);
    }
    return undefined;
  },
  literal(value, validator, path) {
    return equals(value, validator.value)
      ? undefined
      : `${path} must be the literal value${received(value)}`;
  },
  array(value, validator, path) {
    return checkArray(value, validator.element, path, checkValue);
  },
  object(value, validator, path) {
    const fields = plain(value);
    return fields === undefined
      ? checkRecordObject(value, path)
      : checkFields(fields, validator.fields, path);
  },
  record(value, validator, path) {
    return checkRecord(value, validator.key, validator.value, path, checkValue);
  },
  union(value, validator, path) {
    for (const member of validator.members) {
      if (checkValue(value, member, path) === undefined) return undefined;
    }
    return `${path} does not match any union member${received(value)}`;
  },
};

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
  any: scalarChecks.any,
  string: scalarChecks.string,
  number: scalarChecks.float64,
  bigint: scalarChecks.int64,
  commitTs: scalarChecks.commitTs,
  boolean: scalarChecks.boolean,
  bytes: scalarChecks.bytes,
  null: scalarChecks.null,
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

function optional(validator: GenericValidator): boolean {
  return (
    "isOptional" in validator &&
    typeof validator.isOptional === "string" &&
    validator.isOptional === "optional"
  );
}
