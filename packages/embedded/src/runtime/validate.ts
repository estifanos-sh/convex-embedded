import type { GenericValidator, PropertyValidators, ValidatorJSON } from "convex/values";
import { assertValueWalk, equals, fromJson, isNormalized, isSimpleObject } from "./codec";
import { isPendingCommitTs } from "./pending";
import { tableFromId } from "./doc";

/**
 * Validators are implemented as check functions returning the first error message (or
 * `undefined` on success), so union dispatch is a plain loop instead of thrown-Error control
 * flow. The public functions throw on a returned message.
 */

/**
 * Validates an object against Convex property validators.
 *
 * @internal
 */
export function validateFields(
  value: Record<string, unknown>,
  fields: PropertyValidators,
  path: string,
): void {
  raise(checkFields(value, fields, path));
}

/**
 * Validates a value against a runtime Convex validator.
 *
 * @internal
 */
export function validateValue(value: unknown, validator: GenericValidator, path: string): void {
  raise(checkValue(value, validator, path));
}

/**
 * Validates a value against Convex's exported JSON validator shape.
 *
 * @internal
 */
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
    const error = checkValue(value[key], validator as GenericValidator, `${path}.${key}`);
    if (error !== undefined) return error;
  }
  return undefined;
}

function checkValue(value: unknown, validator: GenericValidator, path: string): string | undefined {
  if (isOptional(validator) && value === undefined) return undefined;
  if (value === undefined) return absentError(path);
  return checkValueByKind[validator.kind](value, validator as never, path);
}

type RuntimeValidatorHandlers = {
  [K in GenericValidator["kind"]]: (
    value: unknown,
    validator: Extract<GenericValidator, { kind: K }>,
    path: string,
  ) => string | undefined;
};

const checkValueByKind = {
  any(value, _validator, path) {
    return checkAnyValue(value, path);
  },
  id(value, validator, path) {
    if (typeof value !== "string") return `${path} must be an id${received(value)}`;
    if (validator.tableName && tableFromId(value) !== validator.tableName) {
      return formatIdTableError(path, validator.tableName, value);
    }
    return undefined;
  },
  string(value, _validator, path) {
    return typeof value === "string" ? undefined : `${path} must be a string${received(value)}`;
  },
  float64(value, _validator, path) {
    return typeof value === "number" ? undefined : `${path} must be a number${received(value)}`;
  },
  int64(value, _validator, path) {
    return typeof value === "bigint" ? undefined : `${path} must be an int64${received(value)}`;
  },
  commitTs(value, _validator, path) {
    return typeof value === "bigint" || isPendingCommitTs(value)
      ? undefined
      : `${path} must be a commit timestamp${received(value)}`;
  },
  boolean(value, _validator, path) {
    return typeof value === "boolean" ? undefined : `${path} must be a boolean${received(value)}`;
  },
  bytes(value, _validator, path) {
    return value instanceof ArrayBuffer ? undefined : `${path} must be bytes${received(value)}`;
  },
  null(value, _validator, path) {
    return value === null ? undefined : `${path} must be null${received(value)}`;
  },
  literal(value, validator, path) {
    return equals(value, validator.value)
      ? undefined
      : `${path} must be the literal value${received(value)}`;
  },
  array(value, validator, path) {
    if (!Array.isArray(value)) return `${path} must be an array${received(value)}`;
    for (const [i, entry] of value.entries()) {
      const error = checkValue(entry, validator.element, `${path}[${i}]`);
      if (error !== undefined) return error;
    }
    return undefined;
  },
  object(value, validator, path) {
    const shape = checkRecordObject(value, path);
    if (shape !== undefined) return shape;
    return checkFields(value as Record<string, unknown>, validator.fields, path);
  },
  record(value, validator, path) {
    const shape = checkRecordObject(value, path);
    if (shape !== undefined) return shape;
    for (const [key, entry] of Object.entries(value as Record<string, unknown>)) {
      const nameError = recordKeyError(key, path);
      if (nameError !== undefined) return nameError;
      const keyError = checkValue(key, validator.key, `${path}.${key} key`);
      if (keyError !== undefined) return keyError;
      const error = checkValue(entry, validator.value, `${path}.${key}`);
      if (error !== undefined) return error;
    }
    return undefined;
  },
  union(value, validator, path) {
    for (const member of validator.members) {
      if (checkValue(value, member, path) === undefined) return undefined;
    }
    return `${path} does not match any union member${received(value)}`;
  },
} satisfies RuntimeValidatorHandlers;

function checkJson(value: unknown, validator: ValidatorJSON, path: string): string | undefined {
  // Without this the handlers below report an absent required field as a type mismatch, which
  // reads identically to a value of the wrong type but has a completely different cause.
  if (value === undefined) return absentError(path);
  return checkJsonByType[validator.type](value, validator as never, path);
}

type JsonValidatorHandlers = {
  [K in ValidatorJSON["type"]]: (
    value: unknown,
    validator: Extract<ValidatorJSON, { type: K }>,
    path: string,
  ) => string | undefined;
};

const checkJsonByType = {
  any(value, _validator, path) {
    return checkAnyValue(value, path);
  },
  id(value, validator, path) {
    if (typeof value !== "string") return `${path} must be an id${received(value)}`;
    if (tableFromId(value) !== validator.tableName) {
      return formatIdTableError(path, validator.tableName, value);
    }
    return undefined;
  },
  string(value, _validator, path) {
    return typeof value === "string" ? undefined : `${path} must be a string${received(value)}`;
  },
  number(value, _validator, path) {
    return typeof value === "number" ? undefined : `${path} must be a number${received(value)}`;
  },
  bigint(value, _validator, path) {
    return typeof value === "bigint" ? undefined : `${path} must be an int64${received(value)}`;
  },
  commitTs(value, _validator, path) {
    return typeof value === "bigint" || isPendingCommitTs(value)
      ? undefined
      : `${path} must be a commit timestamp${received(value)}`;
  },
  boolean(value, _validator, path) {
    return typeof value === "boolean" ? undefined : `${path} must be a boolean${received(value)}`;
  },
  bytes(value, _validator, path) {
    return value instanceof ArrayBuffer ? undefined : `${path} must be bytes${received(value)}`;
  },
  null(value, _validator, path) {
    return value === null ? undefined : `${path} must be null${received(value)}`;
  },
  literal(value, validator, path) {
    return equals(value, fromJson(validator.value))
      ? undefined
      : `${path} must be the literal value${received(value)}`;
  },
  array(value, validator, path) {
    if (!Array.isArray(value)) return `${path} must be an array${received(value)}`;
    for (const [i, entry] of value.entries()) {
      const error = checkJson(entry, validator.value, `${path}[${i}]`);
      if (error !== undefined) return error;
    }
    return undefined;
  },
  object(value, validator, path) {
    const shape = checkRecordObject(value, path);
    if (shape !== undefined) return shape;
    return checkJsonFields(value as Record<string, unknown>, validator.value, path);
  },
  record(value, validator, path) {
    const shape = checkRecordObject(value, path);
    if (shape !== undefined) return shape;
    for (const [key, entry] of Object.entries(value as Record<string, unknown>)) {
      const nameError = recordKeyError(key, path);
      if (nameError !== undefined) return nameError;
      const keyError = checkJson(key, validator.keys, `${path}.${key} key`);
      if (keyError !== undefined) return keyError;
      const error = checkJson(entry, validator.values.fieldType, `${path}.${key}`);
      if (error !== undefined) return error;
    }
    return undefined;
  },
  union(value, validator, path) {
    for (const member of validator.value) {
      if (checkJson(value, member, path) === undefined) return undefined;
    }
    return `${path} does not match any union member${received(value)}`;
  },
} satisfies JsonValidatorHandlers;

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

/** `v.any()` only requires a representable Convex value; branded values short-circuit. */
function checkAnyValue(value: unknown, path: string): string | undefined {
  if (isNormalized(value)) return undefined;
  try {
    assertValueWalk(value, path);
    return undefined;
  } catch (error) {
    return (error as Error).message;
  }
}

function checkRecordObject(value: unknown, path: string): string | undefined {
  return isSimpleObject(value) ? undefined : `${path} must be an object${received(value)}`;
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

/** Names what actually arrived, so a wrong type is never mistaken for a missing field. */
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

function isOptional(validator: GenericValidator): boolean {
  return (
    "isOptional" in validator &&
    typeof validator.isOptional === "string" &&
    validator.isOptional === "optional"
  );
}
