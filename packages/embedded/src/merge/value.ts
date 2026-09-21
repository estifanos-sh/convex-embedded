import { framed, u64be, u8, vu32 } from "./bytes.js";
import { compareBytes, concat } from "./identity.js";
import type { ByteReader } from "./reader.js";
import { refuse } from "./refusal.js";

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
const OPERATION_ID_BYTES = 25;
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
export const Magnitude = {
  decode(reader: ByteReader): bigint {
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
  },
  encode(value: bigint): Uint8Array {
    if (value === 0n) return u8(0x00);
    const negative = value < 0n;
    let magnitude = negative ? -value : value;
    const bytes: number[] = [];
    while (magnitude > 0n) {
      bytes.unshift(Number(magnitude & 0xffn));
      magnitude >>= 8n;
    }
    return concat(u8((negative ? 0x80 : 0x00) | bytes.length), Uint8Array.from(bytes));
  },
};

export const Value = {
  decode(reader: ByteReader, depth = 0): MergeValue {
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
        return { kind: "bigint", value: Magnitude.decode(reader) };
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
        for (let index = 0; index < count; index += 1) items.push(Value.decode(reader, depth + 1));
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
          // Ordered and unique by raw UTF-8 bytes, so one object has exactly one encoding.
          if (previous !== undefined && compareBytes(previous, keyBytes) >= 0) {
            refuse("nonCanonical");
          }
          previous = keyBytes;
          let key: string;
          try {
            key = utf8.decode(keyBytes);
          } catch {
            return refuse("invalidUtf8");
          }
          entries.push({ key, value: Value.decode(reader, depth + 1) });
        }
        return { kind: "object", entries };
      }
      default:
        return refuse("unknownTag");
    }
  },

  /** Written in the tag order the decoder reads. */
  encode(value: MergeValue): Uint8Array {
    switch (value.kind) {
      case "null":
        return u8(TAG_NULL);
      case "boolean":
        return u8(value.value ? TAG_TRUE : TAG_FALSE);
      case "string":
        return concat(u8(TAG_STRING), framed(encoder.encode(value.value)));
      case "bigint":
        return concat(u8(TAG_BIGINT), Magnitude.encode(value.value));
      case "number":
        return concat(u8(TAG_NUMBER), u64be(value.bits));
      case "bytes":
        return concat(u8(TAG_BYTES), framed(value.value));
      case "container":
        return concat(u8(TAG_CONTAINER), value.operationId);
      case "array":
        return concat(u8(TAG_ARRAY), vu32(value.items.length), ...value.items.map(Value.encode));
      case "object":
        return concat(
          u8(TAG_OBJECT),
          vu32(value.entries.length),
          ...value.entries.flatMap((entry) => [
            framed(encoder.encode(entry.key)),
            Value.encode(entry.value),
          ]),
        );
    }
  },

  /**
   * Structural equality.
   *
   * The canonical key is a diagnostic rendering and must never be used for this (the rule). It
   * genuinely collapses: one string `"a,string:b"` renders exactly as two strings `"a"` and `"b"`,
   * and the corpus carries that pair to prove the point. Equality walks the decoded values instead.
   */
  equal(left: MergeValue, right: MergeValue): boolean {
    switch (left.kind) {
      case "null":
        return right.kind === "null";
      case "boolean":
        return right.kind === "boolean" && left.value === right.value;
      case "string":
        return right.kind === "string" && left.value === right.value;
      case "bigint":
        return right.kind === "bigint" && left.value === right.value;
      case "number":
        // Raw bits, so +0 and -0 stay distinct and the one canonical NaN equals itself.
        return right.kind === "number" && left.bits === right.bits;
      case "bytes":
        return right.kind === "bytes" && compareBytes(left.value, right.value) === 0;
      case "container":
        return (
          right.kind === "container" && compareBytes(left.operationId, right.operationId) === 0
        );
      case "array":
        return right.kind === "array" && sameList(left.items, right.items, Value.equal);
      case "object":
        return (
          right.kind === "object" &&
          sameList(
            left.entries,
            right.entries,
            (mine, theirs) => mine.key === theirs.key && Value.equal(mine.value, theirs.value),
          )
        );
    }
  },
};

const sameList = <T>(
  left: readonly T[],
  right: readonly T[],
  same: (left: T, right: T) => boolean,
): boolean =>
  left.length === right.length &&
  left.every((item, index) => {
    const other = right[index];
    return other !== undefined && same(item, other);
  });
