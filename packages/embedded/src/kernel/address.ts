/**
 * A container address on the production wire: the schema-typed root, or one dynamic container.
 *
 * Two bytes of grammar and four ways to be wrong, and the order they are reported in is the
 * contract. A tag nobody defines is refused before anything is read past it, because whatever
 * follows an unknown tag is not a length, an identity, or a suffix — it is bytes whose meaning
 * depends on the tag that was not understood. Only once the tag is known does the shape of the rest
 * mean anything.
 */

const ROOT = 0x00;
const DYNAMIC = 0x01;
const OPERATION_ID_BYTES = 25;
const ACTOR_BYTES = 16;

export type AddressRejection = "unknownTag" | "truncated" | "zeroActor" | "trailingBytes";

export type Address =
  | { readonly status: "valid"; readonly kind: "root" }
  | { readonly status: "valid"; readonly kind: "dynamic"; readonly operationIdHex: string }
  | { readonly status: "rejected"; readonly code: AddressRejection };

const hex = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

/**
 * Decode one complete address.
 *
 * `zeroActor` is reported ahead of `trailingBytes` when both hold. An identity that cannot exist is
 * a stronger statement about the input than an unread suffix: the suffix might be a framing mistake
 * the caller can fix, while a zero actor means the address names nothing whatever else is repaired.
 */
export const decodeAddress = (bytes: Uint8Array): Address => {
  if (bytes.length === 0) return { status: "rejected", code: "truncated" };
  const tag = bytes[0]!;
  if (tag !== ROOT && tag !== DYNAMIC) return { status: "rejected", code: "unknownTag" };

  if (tag === ROOT) {
    if (bytes.length > 1) return { status: "rejected", code: "trailingBytes" };
    return { status: "valid", kind: "root" };
  }

  if (bytes.length < 1 + OPERATION_ID_BYTES) return { status: "rejected", code: "truncated" };
  const operation = bytes.subarray(1, 1 + OPERATION_ID_BYTES);
  if (operation.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) {
    return { status: "rejected", code: "zeroActor" };
  }
  if (bytes.length > 1 + OPERATION_ID_BYTES) return { status: "rejected", code: "trailingBytes" };
  return { status: "valid", kind: "dynamic", operationIdHex: hex(operation) };
};

/** The root is one byte; a dynamic container is its tag and the operation that created it. */
export const encodeAddress = (operationId: Uint8Array | null): Uint8Array => {
  if (operationId === null) return Uint8Array.of(ROOT);
  if (operationId.length !== OPERATION_ID_BYTES) throw new Error("operation id width");
  const bytes = new Uint8Array(1 + OPERATION_ID_BYTES);
  bytes[0] = DYNAMIC;
  bytes.set(operationId, 1);
  return bytes;
};

export { ROOT, DYNAMIC, OPERATION_ID_BYTES };
