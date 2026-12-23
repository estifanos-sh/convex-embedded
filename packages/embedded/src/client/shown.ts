import type { JSONValue, ObjectFieldType, ValidatorJSON } from "convex/values";

import { commitTsPlaceholder } from "../lib/commit";
import { compare } from "../lib/compare";
import { record } from "../lib/record";
import { base64 } from "../lib/base64";
import { Value } from "./value";
import type { Validated } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Validated} */
const ESCAPES: Readonly<Record<string, string>> = {
  '"': '\\"',
  "\\": "\\\\",
  "\0": "\\0",
  "\t": "\\t",
  "\n": "\\n",
  "\r": "\\r",
};

/** {@link Validated} */
export function sortedFields<T>(object: Readonly<Record<string, T>>): [string, T][] {
  return Object.entries(object)
    .filter(([, held]) => held !== undefined)
    .sort(([left], [right]) => compare(left, right));
}

/** {@link Validated} */
export function valueText(value: unknown): string {
  if (value === commitTsPlaceholder) return String(2n ** 63n - 1n);
  if (typeof value === "string") return quoted(value);
  if (typeof value === "number") return float(value, 1e-4).replace("e+", "e");
  if (value instanceof ArrayBuffer) return `b${JSON.stringify(base64(new Uint8Array(value)))}`;
  if (Array.isArray(value)) return `[${value.map(valueText).join(", ")}]`;
  const object = record(value);
  return object === undefined
    ? String(value)
    : `{${sortedFields(object)
        .map(([key, held]) => `${key}: ${valueText(held)}`)
        .join(", ")}}`;
}

/** {@link Validated} */
function quoted(value: string): string {
  const escaped = value.replace(
    /["\\]|(?! )[\p{C}\p{Z}\p{Grapheme_Extend}]/gu,
    (char) => ESCAPES[char] ?? `\\u{${(char.codePointAt(0) ?? 0).toString(16)}}`,
  );
  return `"${escaped}"`;
}

/** {@link Validated} */
function float(value: number, least: number): string {
  if (!Number.isFinite(value)) return String(value).replace("Infinity", "inf");
  if (Object.is(value, -0)) return "-0.0";
  const size = Math.abs(value);
  if (size !== 0 && (size >= 1e16 || size < least)) return value.toExponential();
  return Number.isInteger(value) ? `${value}.0` : String(value);
}

/** {@link Validated} */
export function validatorText(validator: ValidatorJSON): string {
  switch (validator.type) {
    case "id":
      return `v.id("${validator.tableName}")`;
    case "number":
      return "v.float64()";
    case "bigint":
      return "v.int64()";
    case "literal":
      return `v.literal(${literal(validator.value)})`;
    case "array":
      return `v.array(${validatorText(validator.value)})`;
    case "record":
      return `v.record(${validatorText(validator.keys)}, ${fieldText(validator.values)})`;
    case "union":
      return `v.union(${validator.value.map(validatorText).join(", ")})`;
    case "object":
      return `v.object({${sortedFields(validator.value)
        .map(([key, held]) => `${key}: ${fieldText(held)}`)
        .join(", ")}})`;
    case "function": {
      const { fnType, args, returns } = validator;
      const typed = [
        ...(fnType === undefined ? [] : [`fnType: "${fnType}"`]),
        ...(args === undefined ? [] : [`args: ${validatorText(args)}`]),
        ...(returns === undefined ? [] : [`returns: ${validatorText(returns)}`]),
      ];
      return typed.length === 0 ? "v.function()" : `v.function({ ${typed.join(", ")} })`;
    }
    case "any":
    case "null":
    case "boolean":
    case "string":
    case "bytes":
    case "commitTs":
      return `v.${validator.type}()`;
  }
}

function fieldText({ fieldType, optional }: ObjectFieldType): string {
  return optional ? `v.optional(${validatorText(fieldType)})` : validatorText(fieldType);
}

function literal(json: JSONValue): string {
  const value = Value.convex(json);
  if (typeof value === "bigint") return "<bigint>";
  if (typeof value !== "number") return JSON.stringify(value);
  return Number.isFinite(value) ? float(value, 1e-5) : "<number>";
}
