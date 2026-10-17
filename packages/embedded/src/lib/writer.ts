import { commitTsPlaceholder } from "./commit";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "./error";
import { Tag } from "./tag";
import { LIMITS } from "./limits";
import { Minted } from "./minted";

const encoder = new TextEncoder();
/**
 * The longest text {@link Writer.str} copies itself: a call into the encoder costs V8 (Node's
 * encoder is a C++ binding) what a copy of about seventy code units does, and Hermes, which
 * interprets the copy, what one of about five does; measured on both (2026-10-17), eight keeps
 * field names off the encoder on V8 and costs Hermes little.
 */
const COPIED = 8;
const TWO_POW_32 = 2 ** 32;
const MIN_INT64 = -(2n ** 63n);
const MAX_INT64 = 2n ** 63n - 1n;
const MIN_SAFE = BigInt(Number.MIN_SAFE_INTEGER);
const MAX_SAFE = BigInt(Number.MAX_SAFE_INTEGER);

/** The encoder of the call protocol (`crates/binding`): one growing buffer every value appends to. */
export class Writer {
  private buffer: Uint8Array<ArrayBuffer>;
  #view: DataView | undefined;
  private at = 0;

  constructor(capacity = 64) {
    this.buffer = new Uint8Array(capacity);
  }

  /** A view over the buffer, made when a float is first written: most messages hold none. */
  private get view(): DataView {
    return (this.#view ??= new DataView(this.buffer.buffer));
  }

  /** An answer: the ok status, then what `write` writes of `value`. */
  static reply<T>(value: T, write: (out: Writer, value: T) => void): Uint8Array {
    const out = new Writer();
    out.byte(0);
    write(out, value);
    return out.finish();
  }

  /** The bytes `write` writes: a codec that builds its encoding from parts writes each with one. */
  static encode(write: (out: Writer) => void, capacity = 16): Uint8Array<ArrayBuffer> {
    const out = new Writer(capacity);
    write(out);
    return out.finish();
  }

  /** `request` with `tail` after it, for a transport that carries a call as one buffer. */
  static join(request: Uint8Array, tail: Uint8Array | undefined): Uint8Array {
    if (tail === undefined) return request;
    const joined = new Uint8Array(request.length + tail.length);
    joined.set(request);
    joined.set(tail, request.length);
    return joined;
  }

  /** An answer with nothing in it. */
  static done(): Uint8Array {
    return Uint8Array.of(0);
  }

  /** A failure, answered as its message. */
  static failure(error: unknown): Uint8Array {
    const out = new Writer();
    out.byte(1);
    out.str(error instanceof Error ? error.message : String(error));
    return out.finish();
  }

  finish(): Uint8Array<ArrayBuffer> {
    return this.buffer.subarray(0, this.at);
  }

  private reserve(bytes: number): void {
    const needed = this.at + bytes;
    if (needed <= this.buffer.length) return;
    const grown = new Uint8Array(Math.max(needed, this.buffer.length * 2));
    grown.set(this.buffer.subarray(0, this.at));
    this.buffer = grown;
    this.#view = undefined;
  }

  byte(value: number): void {
    this.reserve(1);
    this.buffer[this.at++] = value;
  }

  bool(value: boolean): void {
    this.byte(value ? 1 : 0);
  }

  /** An unsigned varint of a nonnegative integer below 2^53: minimal LEB128. */
  private varint(value: number): void {
    this.reserve(8);
    while (value >= 0x80) {
      this.buffer[this.at++] = (value % 0x80) | 0x80;
      value = Math.floor(value / 0x80);
    }
    this.buffer[this.at++] = value;
  }

  u32(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value >= TWO_POW_32) {
      throw new EmbeddedInvariantError(
        `binding message: ${value} is not a 32-bit unsigned integer`,
      );
    }
    this.varint(value);
  }

  count(value: number): void {
    this.varint(value);
  }

  /** A nonnegative integer below 2^53 as eight big-endian bytes. */
  u64be(value: number): void {
    this.reserve(8);
    const buffer = this.buffer;
    const at = this.at;
    const high = Math.floor(value / TWO_POW_32);
    const low = value >>> 0;
    buffer[at] = high >>> 24;
    buffer[at + 1] = (high >>> 16) & 0xff;
    buffer[at + 2] = (high >>> 8) & 0xff;
    buffer[at + 3] = high & 0xff;
    buffer[at + 4] = low >>> 24;
    buffer[at + 5] = (low >>> 16) & 0xff;
    buffer[at + 6] = (low >>> 8) & 0xff;
    buffer[at + 7] = low & 0xff;
    this.at = at + 8;
  }

  /**
   * A safe integer, zigzag encoded; a fraction is truncated toward zero, as N-API reads a number
   * as an integer. Its zigzag value can pass 2^53, so the low group is written from the halved
   * magnitude and the sign, and the rest from what the group leaves.
   */
  i64(input: number): void {
    const value = Math.trunc(input);
    if (!Number.isSafeInteger(value)) {
      throw new EmbeddedInvariantError(`binding message: ${input} is not a safe integer`);
    }
    const magnitude = value < 0 ? -value - 1 : value;
    const low = (magnitude % 0x40) * 2 + (value < 0 ? 1 : 0);
    const rest = Math.floor(magnitude / 0x40);
    if (rest === 0) {
      this.byte(low);
      return;
    }
    this.byte(low | 0x80);
    this.varint(rest);
  }

  /**
   * A 64-bit integer, zigzag encoded as `i64` writes one. Hermes allocates for every BigInt
   * operation, so a safe value is written as a number.
   */
  bigint(value: bigint): void {
    if (value >= MIN_SAFE && value <= MAX_SAFE) {
      this.i64(Number(value));
      return;
    }
    this.u64(BigInt.asUintN(64, (value << 1n) ^ (value >> 63n)));
  }

  /**
   * An unsigned 64-bit integer as minimal LEB128, the one spelling `crates/value` writes. A value
   * past 2^53 is written from its two 32-bit halves, so no group costs a BigInt operation.
   */
  u64(value: bigint): void {
    if (value <= MAX_SAFE) {
      this.varint(Number(value));
      return;
    }
    let low = Number(BigInt.asUintN(32, value));
    let high = Number(value >> 32n);
    this.reserve(10);
    // The value passes 2^53, so it takes at least eight groups: four whole ones from `low`, the
    // fifth straddling both halves, and the rest from `high`.
    for (let group = 0; group < 4; group++) {
      this.buffer[this.at++] = (low & 0x7f) | 0x80;
      low >>>= 7;
    }
    let rest = low | ((high & 0x7) << 4);
    high >>>= 3;
    while (high > 0) {
      this.buffer[this.at++] = rest | 0x80;
      rest = high & 0x7f;
      high >>>= 7;
    }
    this.buffer[this.at++] = rest;
  }

  /**
   * A signed magnitude, as a count's sum and a merge integer are spelled (`Writer::magnitude` in
   * `crates/value`): a descriptor byte of sign and length, then that many big-endian bytes with
   * no leading zero; zero is the descriptor alone, unsigned.
   */
  magnitude(value: bigint): void {
    let magnitude = value < 0n ? -value : value;
    const bytes: number[] = [];
    for (; magnitude > 0n; magnitude >>= 8n) bytes.push(Number(magnitude & 0xffn));
    if (bytes.length > 0x7f) {
      throw new EmbeddedInvariantError("binding message: a magnitude past 127 bytes");
    }
    this.byte((value < 0n ? 0x80 : 0x00) | bytes.length);
    this.reserve(bytes.length);
    for (let index = bytes.length - 1; index >= 0; index--) this.buffer[this.at++] = bytes[index];
  }

  f64(value: number): void {
    this.reserve(8);
    this.view.setFloat64(this.at, value, true);
    this.at += 8;
  }

  bytes(value: Uint8Array): void {
    this.varint(value.length);
    this.raw(value);
  }

  /** Bytes as they stand, with no length before them: a fixed-width field. */
  raw(value: Uint8Array): void {
    this.reserve(value.length);
    this.buffer.set(value, this.at);
    this.at += value.length;
  }

  /**
   * UTF-8 text behind its byte length. The length prefix is sized for the longest encoding the
   * text can take; when the text encodes shorter and its length needs fewer groups, it moves back
   * so the prefix stays canonical. Text of up to {@link COPIED} code units, as most field names
   * are, is copied unit by unit when it is ASCII; anything longer goes to the encoder.
   */
  str(value: string): void {
    if (value.length <= COPIED && this.ascii(value)) return;
    const most = value.length * 3;
    const width = Writer.width(most);
    // The prefix is written after the text; reserving what its varint reserves keeps that write
    // from growing the buffer past the text it has not counted yet.
    this.reserve(Math.max(width + most, 8));
    const start = this.at + width;
    const { written } = encoder.encodeInto(value, this.buffer.subarray(start, start + most));
    const needed = Writer.width(written);
    if (needed < width) this.buffer.copyWithin(this.at + needed, start, start + written);
    this.varint(written);
    this.at += written;
  }

  /** Short ASCII text written byte for byte behind its one-byte length; else `false`. */
  private ascii(value: string): boolean {
    const length = value.length;
    this.reserve(length + 1);
    const buffer = this.buffer;
    const start = this.at + 1;
    for (let index = 0; index < length; index++) {
      const code = value.charCodeAt(index);
      if (code >= 0x80) return false;
      buffer[start + index] = code;
    }
    buffer[this.at] = length;
    this.at = start + length;
    return true;
  }

  /** The bytes a varint of `value` takes. */
  static width(value: number): number {
    let width = 1;
    for (let rest = value; rest >= 0x80; rest = Math.floor(rest / 0x80)) width++;
    return width;
  }

  /**
   * A Convex value in the one encoding `crates/value` reads: an absent value or field is left
   * out, every NaN is written as one, a string a device mints as an id is written as its table
   * and sixteen bytes (`Minted`), and an object's fields go in ascending UTF-8 order.
   */
  value(value: unknown): void {
    this.nested(value, 0);
  }

  private nested(value: unknown, depth: number): void {
    switch (typeof value) {
      case "undefined":
        this.byte(Tag.NULL);
        return;
      case "bigint":
        if (value < MIN_INT64 || value > MAX_INT64) {
          throw new EmbeddedInvalidArgumentError(
            `binding message: ${value} is not a 64-bit integer`,
          );
        }
        this.byte(Tag.INT64);
        this.bigint(value);
        return;
      case "number":
        this.byte(Tag.FLOAT64);
        this.f64(Number.isNaN(value) ? Number.NaN : value);
        return;
      case "boolean":
        this.byte(value ? Tag.TRUE : Tag.FALSE);
        return;
      case "string": {
        const split = Minted.split(value);
        if (split < 0) {
          this.byte(Tag.STRING);
          this.str(value);
          return;
        }
        this.byte(Tag.ID);
        this.str(value.slice(0, split));
        this.reserve(16);
        Minted.pack(value, split, this.buffer, this.at);
        this.at += 16;
        return;
      }
      case "object":
        if (value === null) {
          this.byte(Tag.NULL);
          return;
        }
        if (value instanceof ArrayBuffer) {
          this.byte(Tag.BYTES);
          this.bytes(new Uint8Array(value));
          return;
        }
        if (ArrayBuffer.isView(value)) {
          this.byte(Tag.BYTES);
          this.bytes(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
          return;
        }
        if (value === commitTsPlaceholder) {
          this.byte(Tag.COMMIT_TS);
          return;
        }
        if (depth >= LIMITS.valueNesting) {
          throw new EmbeddedInvalidArgumentError(
            "binding message: a value nests past the depth limit",
          );
        }
        if (Array.isArray(value)) {
          this.byte(Tag.ARRAY);
          this.count(value.length);
          for (const item of value) this.nested(item, depth + 1);
          return;
        }
        this.object(value, depth);
        return;
      default:
        throw new EmbeddedInvalidArgumentError(
          `binding message: a ${typeof value} is not a Convex value`,
        );
    }
  }

  private object(value: object, depth: number): void {
    const keys: string[] = [];
    let ordered = true;
    for (const key of Object.keys(value)) {
      if (Reflect.get(value, key) === undefined) continue;
      // A stored object holds its fields in ascending order already, so most need no sort.
      if (ordered && keys.length > 0 && compareText(keys[keys.length - 1], key) > 0)
        ordered = false;
      keys.push(key);
    }
    if (!ordered) keys.sort(compareText);
    this.byte(Tag.OBJECT);
    this.count(keys.length);
    for (const key of keys) {
      this.str(key);
      this.nested(Reflect.get(value, key), depth + 1);
    }
  }
}

/**
 * Text in UTF-8 byte order, which is code point order. UTF-16 code units order the same except
 * where a surrogate meets a unit from U+E000 up, so only such a pair is compared by code point.
 */
function compareText(left: string, right: string): number {
  const length = Math.min(left.length, right.length);
  for (let index = 0; index < length; index++) {
    const a = left.charCodeAt(index);
    const b = right.charCodeAt(index);
    if (a === b) continue;
    if (a >= 0xd800 && b >= 0xd800) {
      const pointA = left.codePointAt(index) ?? a;
      const pointB = right.codePointAt(index) ?? b;
      return pointA - pointB;
    }
    return a - b;
  }
  return left.length - right.length;
}
