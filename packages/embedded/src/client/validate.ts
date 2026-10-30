import type { ValidatorJSON } from "convex/values";
import { EmbeddedInvalidArgumentError, errorMessage } from "../lib/error";
import { commitTsPlaceholder } from "../lib/commit";
import { Value } from "./value";
import { Minted } from "../lib/minted";
import { TableNumber } from "../lib/table";
import type { Handle } from "../../../../docs/spec/errors/codes.yaml";

/** convex-backend `MAX_COMMIT_TS` (`crates/value/src/pending.rs`). */
const MAX_COMMIT_TS = 2n ** 63n - 1n;

/** Whether a hosted id names a row of a table: Convex's own `normalizeId` judges it. */
export interface HostedIds {
  holds(table: string, id: string): boolean;
}

/**
 * Refuses `value` unless it matches the declared validator; `path` names it in the refusal. A
 * `v.id` holds an id minted for its table, or a hosted id `ids` says names one of its rows.
 */
export function validateJson(
  value: unknown,
  validator: ValidatorJSON,
  path: string,
  ids: HostedIds,
): void {
  const message = check(value, validator, new Trail(path, ids));
  if (message !== undefined) throw new EmbeddedInvalidArgumentError(message);
}

/**
 * The path a check stands at: its root and the steps to it, a field's name or an item's index,
 * written out only into a refusal, so a value that passes names no path.
 */
class Trail {
  readonly steps: (string | number)[] = [];

  constructor(
    private readonly root: string,
    readonly ids: HostedIds,
  ) {}

  get at(): string {
    return this.root + this.path;
  }

  /** The steps from the root, as Convex's `Path:` names them. */
  get path(): string {
    let path = "";
    for (const step of this.steps) path += typeof step === "number" ? `[${step}]` : `.${step}`;
    return path;
  }

  /** What `check` answers for `value` one `step` down. */
  under(step: string | number, value: unknown, validator: ValidatorJSON): string | undefined {
    this.steps.push(step);
    const message = check(value, validator, this);
    this.steps.pop();
    return message;
  }
}

function check(value: unknown, validator: ValidatorJSON, path: Trail): string | undefined {
  if (value === undefined) return `${path.at} is required but absent`;
  switch (validator.type) {
    case "any":
      try {
        Value.verify(value, path.at);
        return undefined;
      } catch (error) {
        return errorMessage(error);
      }
    case "string":
      return typeof value === "string"
        ? undefined
        : `${path.at} must be a string${received(value)}`;
    case "number":
      return typeof value === "number"
        ? undefined
        : `${path.at} must be a number${received(value)}`;
    // A pending commit timestamp is checked as the `Int64(i64::MAX)` it orders as, which
    // convex-backend validates in its place (`check_pending_args`, `to_document_with_max_commit_ts`).
    case "bigint":
      return typeof value === "bigint" || value === commitTsPlaceholder
        ? undefined
        : `${path.at} must be an int64${received(value)}`;
    case "commitTs":
      return typeof value === "bigint" || value === commitTsPlaceholder
        ? undefined
        : `${path.at} must be a commit timestamp${received(value)}`;
    case "boolean":
      return typeof value === "boolean"
        ? undefined
        : `${path.at} must be a boolean${received(value)}`;
    case "bytes":
      return value instanceof ArrayBuffer
        ? undefined
        : `${path.at} must be bytes${received(value)}`;
    case "null":
      return value === null ? undefined : `${path.at} must be null${received(value)}`;
    case "function":
      return typeof value === "string" && handle(value)
        ? undefined
        : `${path.at} must be a function handle${received(value)}`;
    case "id": {
      if (typeof value !== "string") return `${path.at} must be an id${received(value)}`;
      const minted = Minted.owner(value);
      if (minted === validator.tableName) return undefined;
      // convex-backend `ValidationError::TableNamesDoNotMatch`.
      if (minted !== undefined) {
        const context = path.path === "" ? "" : `Path: ${path.path}`;
        return `Found ID ${JSON.stringify(value)} from table \`${minted}\`, which does not match the table name in validator \`v.id(${JSON.stringify(validator.tableName)})\`.${context}`;
      }
      return path.ids.holds(validator.tableName, value)
        ? undefined
        : `${path.at} must be an id for table ${validator.tableName}; received ${JSON.stringify(value)}. If this id came from stale local data, clear this application's local embedded data.`;
    }
    case "literal":
      return Value.equal(
        value === commitTsPlaceholder ? MAX_COMMIT_TS : value,
        Value.convex(validator.value),
      )
        ? undefined
        : `${path.at} must be the literal value${received(value)}`;
    case "array": {
      if (!Array.isArray(value)) return `${path.at} must be an array${received(value)}`;
      for (let i = 0; i < value.length; i += 1) {
        const error = path.under(i, value[i], validator.value);
        if (error !== undefined) return error;
      }
      return undefined;
    }
    case "object": {
      const fields = Value.plain(value);
      if (fields === undefined) return `${path.at} must be an object${received(value)}`;
      // `for...in` reads a plain object's own keys without the array `Object.keys` makes, which
      // Hermes allocates for every object a write checks.
      for (const key in fields) {
        if (!Object.hasOwn(validator.value, key))
          return `${path.at}.${key} is not a declared field`;
      }
      for (const key in validator.value) {
        const field = validator.value[key];
        if (fields[key] === undefined && field.optional) continue;
        const error = path.under(key, fields[key], field.fieldType);
        if (error !== undefined) return error;
      }
      return undefined;
    }
    case "record": {
      const fields = Value.plain(value);
      if (fields === undefined) return `${path.at} must be an object${received(value)}`;
      for (const [key, entry] of Object.entries(fields)) {
        const error =
          recordKey(key, path) ??
          path.under(`${key} key`, key, validator.keys) ??
          path.under(key, entry, validator.values.fieldType);
        if (error !== undefined) return error;
      }
      return undefined;
    }
    case "union":
      for (const member of validator.value) {
        if (check(value, member, path) === undefined) return undefined;
      }
      return `${path.at} does not match any union member${received(value)}`;
  }
}

/** Whether `text` is a function handle as convex-backend parses one: {@link Handle}. */
function handle(text: string): boolean {
  if (!text.startsWith("function://")) return false;
  const [id = ""] = text.slice("function://".length).split("#", 1);
  return TableNumber.decode(id) !== undefined;
}

function recordKey(key: string, path: Trail): string | undefined {
  if (key.length === 0) return `${path.at}: record keys must be nonempty`;
  if (key.startsWith("$")) return `${path.at}: record key "${key}" starts with a reserved '$'`;
  if (key.startsWith("_")) return `${path.at}: record key "${key}" starts with a reserved '_'`;
  for (let i = 0; i < key.length; i += 1) {
    const code = key.charCodeAt(i);
    if (code < 32 || code >= 127) {
      return `${path.at}: record key "${key}" must contain only non-control ASCII characters`;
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
