import { framed, u64be, u8, vu32, type ByteReader } from "./bytes.js";
import { compareBytes, concat, hex } from "./identity.js";
import { record } from "../lib/record";
import { refuse } from "./refusal.js";
import { compareText } from "./priority.js";

/**
 * The `merge` production value body codec.
 *
 * the rule makes this the normative encoding of the value currency: it
 * canonicalizes NaN, retains infinities, distinguishes `0` from `-0`, walks recursive values, and
 * copies byte inputs. Numbers are therefore carried as their raw IEEE-754 bits rather than as a
 * JavaScript number, because the two zeroes and the one admissible NaN are exactly what a `number`
 * would blur.
 */

const TAG_NULL = 0x00;
const TAG_FALSE = 0x01;
const TAG_TRUE = 0x02;
const TAG_STRING = 0x03;
const TAG_BIGINT = 0x04;
const TAG_NUMBER = 0x05;
const TAG_BYTES = 0x06;
const TAG_CONTAINER = 0x07;
const TAG_ARRAY = 0x08;
const TAG_OBJECT = 0x09;

/** An `OperationId` is `ActorId[16] || counter:u64_be || ordinal:u8` (the rule). */
const OPERATION_ID_BYTES = 26;
const ACTOR_BYTES = 16;
/** A magnitude is at most 256 bits, so the descriptor's length nibble tops out at 32. */
const MAX_BIGINT_MAGNITUDE_BYTES = 32;
const SIGN_BIT = 0x80;
/** Container nesting is bounded so a decoder cannot be driven into unbounded recursion. */
const MAX_DEPTH = 16;
const MAX_ARRAY_ITEMS = 8192;
const MAX_OBJECT_ENTRIES = 1024;
/** The one NaN this codec admits; every other NaN bit pattern is noncanonical. */
const CANONICAL_NAN = 0x7ff8_0000_0000_0000n;

export type MergeValue =
  | { readonly kind: "null" }
  | { readonly kind: "boolean"; readonly value: boolean }
  | { readonly kind: "string"; readonly value: string }
  | { readonly kind: "bigint"; readonly value: bigint }
  | { readonly kind: "number"; readonly bits: bigint }
  | { readonly kind: "bytes"; readonly value: Uint8Array }
  | { readonly kind: "container"; readonly operationId: Uint8Array }
  | { readonly kind: "array"; readonly items: readonly MergeValue[] }
  | {
      readonly kind: "object";
      readonly entries: readonly { readonly key: string; readonly value: MergeValue }[];
    };

const utf8 = new TextDecoder("utf-8", { fatal: true });
const encoder = new TextEncoder();

/**
 * A bare signed magnitude: descriptor then bytes, with no value tag ahead of it.
 *
 * Its own codec because a count delta is exactly this and not a tagged value — the container's
 * type already says the delta is an integer, so a tag would be a second, disagreeable statement of
 * it. Zero has one spelling — no sign, no magnitude — so a signed zero cannot exist.
 */
export function decodeMagnitude(reader: ByteReader): bigint {
  const descriptor = reader.byte();
  const negative = (descriptor & SIGN_BIT) !== 0;
  const length = descriptor & 0x7f;
  if (length > MAX_BIGINT_MAGNITUDE_BYTES) refuse("nonCanonical");
  if (length === 0) {
    if (negative) refuse("nonCanonical");
    return 0n;
  }
  const magnitude = reader.take(length);
  if (magnitude[0] === 0) refuse("nonCanonical");
  let value = 0n;
  for (const byte of magnitude) value = (value << 8n) | BigInt(byte);
  return negative ? -value : value;
}

export function encodeMagnitude(value: bigint): Uint8Array {
  if (value === 0n) return u8(0x00);
  const negative = value < 0n;
  let magnitude = negative ? -value : value;
  const bytes: number[] = [];
  while (magnitude > 0n) {
    bytes.unshift(Number(magnitude & 0xffn));
    magnitude >>= 8n;
  }
  return concat(u8((negative ? 0x80 : 0x00) | bytes.length), Uint8Array.from(bytes));
}

export function decodeValue(reader: ByteReader, depth = 0): MergeValue {
  const tag = reader.byte();
  switch (tag) {
    case TAG_NULL:
      return { kind: "null" };
    case TAG_FALSE:
      return { kind: "boolean", value: false };
    case TAG_TRUE:
      return { kind: "boolean", value: true };
    case TAG_STRING: {
      const length = reader.vu32();
      const bytes = reader.take(length);
      try {
        return { kind: "string", value: utf8.decode(bytes) };
      } catch {
        return refuse("invalidUtf8");
      }
    }
    case TAG_BIGINT:
      return { kind: "bigint", value: decodeMagnitude(reader) };
    case TAG_NUMBER: {
      const bytes = reader.take(8);
      let bits = 0n;
      for (const byte of bytes) bits = (bits << 8n) | BigInt(byte);
      // Every NaN payload but the canonical one is refused, so equal values have equal bytes.
      const exponent = bits & 0x7ff0_0000_0000_0000n;
      const mantissa = bits & 0x000f_ffff_ffff_ffffn;
      if (exponent === 0x7ff0_0000_0000_0000n && mantissa !== 0n && bits !== CANONICAL_NAN) {
        refuse("nonCanonical");
      }
      return { kind: "number", bits };
    }
    case TAG_BYTES:
      return { kind: "bytes", value: reader.take(reader.vu32()) };
    case TAG_CONTAINER: {
      const operationId = reader.take(OPERATION_ID_BYTES);
      if (operationId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
      return { kind: "container", operationId };
    }
    case TAG_ARRAY: {
      if (depth >= MAX_DEPTH) refuse("limitExceeded", "valueNesting");
      const count = reader.vu32();
      // Counted before any item is read, so an over-large count is reported as the bound it
      // broke rather than as the truncation that reading it would have produced.
      if (count > MAX_ARRAY_ITEMS) refuse("limitExceeded", "arrayItems");
      const items: MergeValue[] = [];
      for (let index = 0; index < count; index += 1) items.push(decodeValue(reader, depth + 1));
      return { kind: "array", items };
    }
    case TAG_OBJECT: {
      if (depth >= MAX_DEPTH) refuse("limitExceeded", "valueNesting");
      const count = reader.vu32();
      if (count > MAX_OBJECT_ENTRIES) refuse("limitExceeded", "objectEntries");
      const entries: { key: string; value: MergeValue }[] = [];
      let previous: Uint8Array | undefined;
      for (let index = 0; index < count; index += 1) {
        const keyBytes = reader.take(reader.vu32());
        let key: string;
        try {
          key = utf8.decode(keyBytes);
        } catch {
          return refuse("invalidUtf8");
        }
        // Ordered and unique by raw UTF-8 bytes, so one object has exactly one encoding.
        if (previous !== undefined && compareBytes(previous, keyBytes) >= 0) {
          refuse("nonCanonical");
        }
        previous = keyBytes;
        entries.push({ key, value: decodeValue(reader, depth + 1) });
      }
      return { kind: "object", entries };
    }
    default:
      return refuse("unknownTag");
  }
}

/** Written in the tag order the decoder reads. */
export function encodeValue(value: MergeValue): Uint8Array {
  switch (value.kind) {
    case "null":
      return u8(TAG_NULL);
    case "boolean":
      return u8(value.value ? TAG_TRUE : TAG_FALSE);
    case "string":
      return concat(u8(TAG_STRING), framed(encoder.encode(value.value)));
    case "bigint":
      return concat(u8(TAG_BIGINT), encodeMagnitude(value.value));
    case "number":
      return concat(u8(TAG_NUMBER), u64be(value.bits));
    case "bytes":
      return concat(u8(TAG_BYTES), framed(value.value));
    case "container":
      return concat(u8(TAG_CONTAINER), value.operationId);
    case "array":
      return concat(u8(TAG_ARRAY), vu32(value.items.length), ...value.items.map(encodeValue));
    case "object":
      return concat(
        u8(TAG_OBJECT),
        vu32(value.entries.length),
        ...value.entries.flatMap((entry) => [
          framed(encoder.encode(entry.key)),
          encodeValue(entry.value),
        ]),
      );
  }
}

/**
 * One Convex value as the value currency, each type as itself: a float64 keeps its bits (NaN in
 * its one canonical spelling, -0 apart from 0), an int64 is an integer, and bytes are bytes, as
 * the device's seed spells them from the same value.
 */
export const mergeValue = (json: unknown): MergeValue => {
  if (json === null || json === undefined) return { kind: "null" };
  if (typeof json === "boolean") return { kind: "boolean", value: json };
  if (typeof json === "string") return { kind: "string", value: json };
  if (typeof json === "bigint") return { kind: "bigint", value: json };
  if (typeof json === "number") {
    const view = new DataView(new ArrayBuffer(8));
    view.setFloat64(0, Number.isNaN(json) ? Number.NaN : json, false);
    const bits = Number.isNaN(json) ? CANONICAL_NAN : view.getBigUint64(0, false);
    return { kind: "number", bits };
  }
  if (json instanceof ArrayBuffer) return { kind: "bytes", value: new Uint8Array(json.slice(0)) };
  if (Array.isArray(json)) return { kind: "array", items: json.map(mergeValue) };
  const entries = Object.entries(record(json) ?? {})
    .map(([key, value]) => ({ key, value: mergeValue(value) }))
    // Ordered by the key's raw UTF-8 bytes, because that is the only order the decoder accepts and
    // the order the client's own map gives it.
    .sort((left, right) => compareText(left.key, right.key));
  return { kind: "object", entries };
};

/**
 * Convex's index-key tags (convex-backend `crates/value/src/sorting.rs` at
 * 306d92ae7c6dd52069ada3cf191f3688895a34a9), and two it never writes for the values a field holds
 * that Convex has no type for: an integer outside int64 and a container reference.
 */
const KEY = {
  null: 0x03,
  zero: 0x08,
  float: 0x0d,
  false: 0x0e,
  true: 0x0f,
  string: 0x10,
  bytes: 0x11,
  array: 0x12,
  object: 0x15,
  wideInteger: 0x16,
  container: 0x17,
  terminator: 0x00,
  escape: 0xff,
} as const;

const INT64_MIN = -(1n << 63n);
const INT64_MAX = (1n << 63n) - 1n;
const UINT64_MASK = (1n << 64n) - 1n;

/**
 * A value's key as Convex orders it in an index (`write_sort_key`), in hex: keys compare as Convex
 * compares the values and are equal exactly when the values are. `crates/merge/src/protocol.rs`
 * `CanonicalValue::key` writes the same bytes.
 */
export const valueKey = (value: MergeValue): string => hex(valueKeyBytes(value));

/** {@link valueKey}'s bytes. */
export const valueKeyBytes = (value: MergeValue): Uint8Array => {
  const out: number[] = [];
  writeKey(value, out);
  return Uint8Array.from(out);
};

const writeKey = (value: MergeValue, out: number[]): void => {
  switch (value.kind) {
    case "null":
      out.push(KEY.null);
      return;
    case "boolean":
      out.push(value.value ? KEY.true : KEY.false);
      return;
    case "bigint":
      if (value.value >= INT64_MIN && value.value <= INT64_MAX) {
        writeInteger(value.value, out);
      } else {
        out.push(KEY.wideInteger);
        writeEscaped(encoder.encode(value.value.toString(10)), out);
      }
      return;
    case "number":
      out.push(KEY.float);
      writeUnsigned(
        value.bits >> 63n === 1n ? ~value.bits & UINT64_MASK : value.bits | (1n << 63n),
        8,
        out,
      );
      return;
    case "string":
      out.push(KEY.string);
      writeEscaped(encoder.encode(value.value), out);
      return;
    case "bytes":
      out.push(KEY.bytes);
      writeEscaped(value.value, out);
      return;
    case "container":
      out.push(KEY.container, ...value.operationId);
      return;
    case "array":
      out.push(KEY.array);
      for (const item of value.items) writeKey(item, out);
      out.push(KEY.terminator);
      return;
    case "object":
      out.push(KEY.object);
      for (const entry of value.entries) {
        writeEscaped(encoder.encode(entry.key), out);
        // An empty field name is told apart from the object's end.
        if (entry.key === "") out.push(KEY.escape);
        writeKey(entry.value, out);
      }
      out.push(KEY.terminator);
      return;
  }
};

/** An int64 in the fewest of 1, 2, 4 or 8 big-endian bytes, its tag that many steps from zero's. */
const writeInteger = (integer: bigint, out: number[]): void => {
  if (integer === 0n) {
    out.push(KEY.zero);
    return;
  }
  const steps = fits(integer, 8n) ? 1 : fits(integer, 16n) ? 2 : fits(integer, 32n) ? 3 : 4;
  out.push(integer < 0n ? KEY.zero - steps : KEY.zero + steps);
  writeUnsigned(BigInt.asUintN(64, integer), 1 << (steps - 1), out);
};

const fits = (integer: bigint, bits: bigint): boolean =>
  integer >= -(1n << (bits - 1n)) && integer < 1n << (bits - 1n);

/** The low `width` bytes of `value`, big-endian. */
const writeUnsigned = (value: bigint, width: number, out: number[]): void => {
  for (let at = width - 1; at >= 0; at -= 1) out.push(Number((value >> BigInt(8 * at)) & 0xffn));
};

/** `bytes` with every terminator escaped, then a terminator. */
const writeEscaped = (bytes: Uint8Array, out: number[]): void => {
  for (const byte of bytes) {
    out.push(byte);
    if (byte === KEY.terminator) out.push(KEY.escape);
  }
  out.push(KEY.terminator);
};
