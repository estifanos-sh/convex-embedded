import type { ValidatorJSON } from "convex/values";
import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { commitTsPlaceholder } from "../lib/commit";
import { Value } from "./value";
import { owner } from "./doc";

/** Refuses `value` unless it matches the declared validator; `path` names it in the refusal. */
export function validateJson(value: unknown, validator: ValidatorJSON, path: string): void {
  const message = check(value, validator, path);
  if (message !== undefined) throw new EmbeddedInvalidArgumentError(message);
}

/** Whether `value` matches the declared validator. */
export function admitted(value: unknown, validator: ValidatorJSON): boolean {
  return check(value, validator, "value") === undefined;
}

function check(value: unknown, validator: ValidatorJSON, path: string): string | undefined {
  if (value === undefined) return `${path} is required but absent`;
  switch (validator.type) {
    case "any":
      try {
        Value.verify(value, path);
        return undefined;
      } catch (error) {
        return errorMessage(error);
      }
    case "string":
      return typeof value === "string" ? undefined : `${path} must be a string${received(value)}`;
    case "number":
      return typeof value === "number" ? undefined : `${path} must be a number${received(value)}`;
    case "bigint":
      return typeof value === "bigint" ? undefined : `${path} must be an int64${received(value)}`;
    case "commitTs":
      return typeof value === "bigint" || value === commitTsPlaceholder
        ? undefined
        : `${path} must be a commit timestamp${received(value)}`;
    case "boolean":
      return typeof value === "boolean" ? undefined : `${path} must be a boolean${received(value)}`;
    case "bytes":
      return value instanceof ArrayBuffer ? undefined : `${path} must be bytes${received(value)}`;
    case "null":
      return value === null ? undefined : `${path} must be null${received(value)}`;
    case "id":
      if (typeof value !== "string") return `${path} must be an id${received(value)}`;
      return owner(value) === validator.tableName
        ? undefined
        : `${path} must be an id for table ${validator.tableName}; received ${JSON.stringify(value)}. If this came from stale local browser data, clear local data for this origin, including OPFS/storage buckets. Clearing only localStorage does not reset the embedded database.`;
    case "literal":
      return Value.equal(value, Value.convex(validator.value))
        ? undefined
        : `${path} must be the literal value${received(value)}`;
    case "array": {
      if (!Array.isArray(value)) return `${path} must be an array${received(value)}`;
      for (const [i, entry] of value.entries()) {
        const error = check(entry, validator.value, `${path}[${i}]`);
        if (error !== undefined) return error;
      }
      return undefined;
    }
    case "object": {
      const fields = Value.plain(value);
      if (fields === undefined) return `${path} must be an object${received(value)}`;
      for (const key of Object.keys(fields)) {
        if (!Object.hasOwn(validator.value, key)) return `${path}.${key} is not a declared field`;
      }
      for (const [key, field] of Object.entries(validator.value)) {
        if (fields[key] === undefined && field.optional) continue;
        const error = check(fields[key], field.fieldType, `${path}.${key}`);
        if (error !== undefined) return error;
      }
      return undefined;
    }
    case "record": {
      const fields = Value.plain(value);
      if (fields === undefined) return `${path} must be an object${received(value)}`;
      for (const [key, entry] of Object.entries(fields)) {
        const error =
          recordKey(key, path) ??
          check(key, validator.keys, `${path}.${key} key`) ??
          check(entry, validator.values.fieldType, `${path}.${key}`);
        if (error !== undefined) return error;
      }
      return undefined;
    }
    case "union":
      for (const member of validator.value) {
        if (check(value, member, path) === undefined) return undefined;
      }
      return `${path} does not match any union member${received(value)}`;
  }
}

function recordKey(key: string, path: string): string | undefined {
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

function received(value: unknown): string {
  if (value === null) return "; received null";
  if (Array.isArray(value)) return "; received an array";
  if (value instanceof ArrayBuffer) return "; received bytes";
  const kind = typeof value;
  return kind === "object" ? "; received an object" : `; received a ${kind}`;
}
