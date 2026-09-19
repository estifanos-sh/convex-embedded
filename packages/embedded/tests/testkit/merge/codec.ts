import { hex } from "../../../src/merge/identity.js";
import {
  ByteReader,
  Refusal,
  refuse,
  readValue,
  type MergeValue,
  type ValueMeter,
} from "../../../src/merge/value.js";
import { readAuthored, type OperationType } from "../../../src/merge/operation.js";

export type ValueRejection =
  | "truncated"
  | "unknownTag"
  | "nonCanonical"
  | "invalidUtf8"
  | "limitExceeded"
  | "zeroActor";

export type ValueResult =
  | { readonly status: "valid"; readonly key: string; readonly value: MergeValue }
  | {
      readonly status: "rejected";
      readonly code: ValueRejection;
      readonly meter?: ValueMeter;
    };

/** The canonical spelling used for equality, map keys, and diagnostics. */
export function canonicalKey(value: MergeValue): string {
  switch (value.kind) {
    case "null":
      return "null";
    case "boolean":
      return `boolean:${value.value}`;
    case "string":
      return `string:${value.value}`;
    case "bigint":
      return `bigint:${value.value.toString(10)}`;
    case "number":
      return `number:${value.bits.toString(16).padStart(16, "0")}`;
    case "bytes":
      return `bytes:${hex(value.value)}`;
    case "container":
      return `container:${hex(value.operationId)}`;
    case "array":
      return `array:[${value.items.map(canonicalKey).join(",")}]`;
    case "object":
      return `object:{${value.entries
        .map((entry) => `${entry.key}=${canonicalKey(entry.value)}`)
        .join(",")}}`;
  }
}

/** Decodes one complete value. Trailing bytes are the caller's to reject, not this reader's. */
export function decodeValue(bytes: Uint8Array): ValueResult {
  try {
    const value = readValue(new ByteReader(bytes), 0);
    return { status: "valid", key: canonicalKey(value), value };
  } catch (error) {
    if (error instanceof Refusal) {
      return error.meter === undefined
        ? { status: "rejected", code: error.code }
        : { status: "rejected", code: error.code, meter: error.meter };
    }
    throw error;
  }
}

export type OperationRejection = ValueRejection | "scalarOffsetOverflow" | "trailingBytes";

export type OperationMeter = ValueMeter | "referencedIdsPerOperation";

export type OperationResult =
  | { readonly status: "valid"; readonly type: OperationType }
  | {
      readonly status: "rejected";
      readonly code: OperationRejection;
      readonly meter?: OperationMeter;
    };

/** Decodes one operation alone. A suffix is never ignored: it owns its whole frame. */
export function decodeOperation(bytes: Uint8Array): OperationResult {
  try {
    const reader = new ByteReader(bytes);
    const type = readAuthored(reader).type;
    if (!reader.exhausted) refuse("trailingBytes");
    return { status: "valid", type };
  } catch (error) {
    if (error instanceof Refusal) {
      const code = error.code as OperationRejection;
      return error.meter === undefined
        ? { status: "rejected", code }
        : { status: "rejected", code, meter: error.meter };
    }
    throw error;
  }
}
