import type { FieldValue, Identity } from "../merge/binding";
import { CONTAINER_KINDS, type ContainerKind } from "../merge/operation";
import { compareBytes } from "../merge/identity";
import { base64 } from "../lib/base64";

import type { NativeFieldToken } from "../storage/types";

type Token = Identity<unknown, unknown>;

export function toNativeFieldToken(value: Token): NativeFieldToken {
  if (!value || !(value.bytes instanceof ArrayBuffer) || typeof value.key !== "string")
    throw new Error("Invalid causal identity");
  return { bytes: new Uint8Array(value.bytes.slice(0)), key: value.key };
}
export function fromNativeFieldToken(value: NativeFieldToken): Token {
  if (!value || !(value.bytes instanceof Uint8Array) || typeof value.key !== "string")
    throw new Error("Invalid native causal identity");
  return Object.freeze({ bytes: Uint8Array.from(value.bytes).buffer, key: value.key });
}
export function encodeNativeFieldValue(value: FieldValue<unknown>): unknown {
  if (value === null) return { type: "null" };
  if (typeof value === "boolean" || typeof value === "string") return { type: typeof value, value };
  if (typeof value === "bigint") return { type: "integer", value: value.toString() };
  if (typeof value === "number") {
    const bytes = new DataView(new ArrayBuffer(8));
    bytes.setFloat64(0, value);
    return {
      type: "float",
      bits: (Number.isNaN(value) ? 0x7ff8000000000000n : bytes.getBigUint64(0))
        .toString(16)
        .padStart(16, "0"),
    };
  }
  if (value instanceof ArrayBuffer) {
    return { type: "bytes", base64: base64(new Uint8Array(value)) };
  }
  if (Array.isArray(value))
    return { type: "array", items: value.map((item) => encodeNativeFieldValue(item)) };
  if (!value || typeof value !== "object") throw new Error("Invalid field value");
  if (
    Object.keys(value).length === 2 &&
    "id" in value &&
    "kind" in value &&
    CONTAINER_KINDS.includes(value.kind as ContainerKind)
  ) {
    const id = toNativeFieldToken(value.id as Token);
    return { type: "container", id: { bytes: [...id.bytes], key: id.key }, kind: value.kind };
  }
  return {
    type: "object",
    entries: Object.entries(value)
      .sort(([a], [b]) => compareBytes(new TextEncoder().encode(a), new TextEncoder().encode(b)))
      .map(([key, item]) => ({
        key,
        value: encodeNativeFieldValue(item),
      })),
  };
}
