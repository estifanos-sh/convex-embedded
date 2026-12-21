import { commitTsPlaceholder } from "./commit";
import { compare } from "./compare";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError, errorMessage } from "./error";
import { Tag } from "./tag";
import { LIMITS } from "./limits";
import { Minted } from "./minted";
import type { Buffer, Encoded, Integers, Names } from "../../../../docs/spec/runtime/value.yaml";
import type { Failure } from "../../../../docs/spec/errors/names.yaml";
import type { Protocol } from "../../../../docs/spec/runtime/calls.yaml";

const TWO_POW_32 = 2 ** 32;
const MIN_INT64 = -(2n ** 63n);
const MAX_INT64 = 2n ** 63n - 1n;
const MIN_SAFE = BigInt(Number.MIN_SAFE_INTEGER);
const MAX_SAFE = BigInt(Number.MAX_SAFE_INTEGER);
const HOSTED = 2 + LIMITS.longestId;

/** {@link Buffer} */
export interface Room {
  grow(buffer: Uint8Array<ArrayBuffer>, kept: number, needed: number): Uint8Array<ArrayBuffer>;
}

/** {@link Protocol} {@link Buffer} */
export class Writer {
  private buffer: Uint8Array<ArrayBuffer>;
  #view: DataView | undefined;
  private at = 0;
  /** {@link Encoded} */
  #spelled: ReadonlyMap<string, string> | undefined;
  #hosted = 0;
  /** {@link Encoded} */
  #sorted: { readonly from: readonly string[]; readonly to: readonly string[] } | undefined;

  constructor(
    capacity = 64,
    private readonly room?: Room,
  ) {
    this.buffer =
      room === undefined ? new Uint8Array(capacity) : room.grow(new Uint8Array(0), 0, capacity);
  }

  /** {@link Buffer} */
  private get view(): DataView {
    return (this.#view ??= new DataView(
      this.buffer.buffer,
      this.buffer.byteOffset,
      this.buffer.length,
    ));
  }

  /** {@link Buffer} */
  static encode(write: (out: Writer) => void, capacity = 16): Uint8Array<ArrayBuffer> {
    const out = new Writer(capacity);
    write(out);
    return out.finish();
  }

  /** {@link Protocol} */
  static join(request: Uint8Array, tail: Uint8Array | undefined): Uint8Array {
    if (tail === undefined) return request;
    const joined = new Uint8Array(request.length + tail.length);
    joined.set(request);
    joined.set(tail, request.length);
    return joined;
  }

  /** {@link Failure} */
  static failure(error: unknown): Uint8Array {
    const out = new Writer();
    out.byte(1);
    out.str(errorMessage(error));
    return out.finish();
  }

  finish(): Uint8Array<ArrayBuffer> {
    this.reserve(0);
    return this.buffer.subarray(0, this.at);
  }

  /** {@link Buffer} */
  wipe(): void {
    this.reserve(0);
    this.buffer.fill(0);
  }

  /** {@link Buffer} */
  clear(length = 0): void {
    this.at = length;
    if (length === 0) this.#hosted = 0;
  }

  /** {@link Buffer} */
  get length(): number {
    return this.at;
  }

  get hosted(): number {
    return this.#hosted;
  }

  private reserve(bytes: number): void {
    const needed = this.at + bytes;
    // docs/spec/runtime/value.yaml, Buffer
    if (needed <= this.buffer.length && this.buffer.length !== 0) return;
    if (this.room === undefined) {
      const grown = new Uint8Array(Math.max(needed, this.buffer.length * 2));
      grown.set(this.buffer.subarray(0, this.at));
      this.buffer = grown;
    } else this.buffer = this.room.grow(this.buffer, this.at, needed);
    this.#view = undefined;
  }

  byte(value: number): void {
    this.reserve(1);
    this.buffer[this.at++] = value;
  }

  bool(value: boolean): void {
    this.byte(value ? 1 : 0);
  }

  /** {@link Integers} */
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

  /** {@link Integers} */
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

  /** {@link Integers} */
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

  /** {@link Integers} */
  bigint(value: bigint): void {
    if (value >= MIN_SAFE && value <= MAX_SAFE) {
      this.i64(Number(value));
      return;
    }
    this.u64(BigInt.asUintN(64, (value << 1n) ^ (value >> 63n)));
  }

  /** {@link Integers} */
  u64(value: bigint): void {
    if (value <= MAX_SAFE) {
      this.varint(Number(value));
      return;
    }
    let low = Number(BigInt.asUintN(32, value));
    let high = Number(value >> 32n);
    this.reserve(10);
    // docs/spec/runtime/value.yaml, Integers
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

  f64(value: number): void {
    this.reserve(8);
    this.view.setFloat64(this.at, value, true);
    this.at += 8;
  }

  bytes(value: Uint8Array): void {
    this.varint(value.length);
    this.raw(value);
  }

  /** {@link Encoded} */
  raw(value: Uint8Array): void {
    this.reserve(value.length);
    this.buffer.set(value, this.at);
    this.at += value.length;
  }

  /** {@link Buffer} */
  str(value: string): void {
    const length = Writer.#counted(value);
    this.reserve(Writer.width(length) + length);
    const buffer = this.buffer;
    let at = this.at;
    let rest = length;
    for (; rest >= 0x80; rest = Math.floor(rest / 0x80)) buffer[at++] = (rest % 0x80) | 0x80;
    buffer[at++] = rest;
    this.at = this.#text(value, at);
  }

  /** {@link Buffer} */
  utf8(value: string): void {
    this.reserve(Writer.#counted(value));
    this.at = this.#text(value, this.at);
  }

  /** {@link Buffer} */
  static utf8(value: string): Uint8Array<ArrayBuffer> {
    const out = new Writer(Writer.#counted(value));
    out.utf8(value);
    return out.finish();
  }

  /** {@link Buffer} */
  static #counted(this: void, value: string): number {
    let bytes = value.length;
    for (let index = 0; index < value.length; index++) {
      const code = value.charCodeAt(index);
      if (code < 0x80) continue;
      if (code < 0x800) bytes += 1;
      else if (Writer.#paired(value, index)) {
        bytes += 2;
        index++;
      } else bytes += 2;
    }
    return bytes;
  }

  static #paired(this: void, value: string, index: number): boolean {
    const code = value.charCodeAt(index);
    const next = index + 1 < value.length ? value.charCodeAt(index + 1) : 0;
    return code >= 0xd800 && code <= 0xdbff && next >= 0xdc00 && next <= 0xdfff;
  }

  /** {@link Buffer} */
  #text(value: string, from: number): number {
    const buffer = this.buffer;
    let at = from;
    for (let index = 0; index < value.length; index++) {
      let code = value.charCodeAt(index);
      if (code < 0x80) {
        buffer[at++] = code;
        continue;
      }
      if (code < 0x800) {
        buffer[at++] = 0xc0 | (code >>> 6);
        buffer[at++] = 0x80 | (code & 0x3f);
        continue;
      }
      if (Writer.#paired(value, index)) {
        code = 0x10000 + ((code - 0xd800) << 10) + (value.charCodeAt(index + 1) - 0xdc00);
        index++;
        buffer[at++] = 0xf0 | (code >>> 18);
        buffer[at++] = 0x80 | ((code >>> 12) & 0x3f);
        buffer[at++] = 0x80 | ((code >>> 6) & 0x3f);
        buffer[at++] = 0x80 | (code & 0x3f);
        continue;
      }
      if (code >= 0xd800 && code <= 0xdfff) code = 0xfffd;
      buffer[at++] = 0xe0 | (code >>> 12);
      buffer[at++] = 0x80 | ((code >>> 6) & 0x3f);
      buffer[at++] = 0x80 | (code & 0x3f);
    }
    return at;
  }

  /** {@link Integers} */
  static width(value: number): number {
    let width = 1;
    for (let rest = value; rest >= 0x80; rest = Math.floor(rest / 0x80)) width++;
    return width;
  }

  /** {@link Encoded} */
  value(value: unknown, spelling?: ReadonlyMap<string, string>): void {
    this.#spelled = spelling;
    try {
      this.nested(value, 0);
    } finally {
      this.#spelled = undefined;
    }
  }

  /** {@link Encoded} */
  body(row: object, omitted: readonly string[], spelling?: ReadonlyMap<string, string>): void {
    this.#spelled = spelling;
    try {
      const keys = this.keys(row, omitted);
      this.byte(Tag.OBJECT);
      this.count(keys.length);
      for (const key of keys) {
        this.field(this.#spell(key));
        this.nested(Reflect.get(row, key), 1);
      }
    } finally {
      this.#spelled = undefined;
    }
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
        const text = this.#spell(value);
        const split = Minted.split(text);
        if (split < 0) {
          this.byte(Tag.STRING);
          this.str(text);
          return;
        }
        const start = this.at;
        this.byte(Tag.ID);
        this.str(text.slice(0, split));
        this.reserve(16);
        Minted.pack(text, split, this.buffer, this.at);
        this.at += 16;
        this.#hosted += Math.max(0, HOSTED - (this.at - start));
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

  /** {@link Encoded} */
  private keys(value: object, omitted?: readonly string[]): readonly string[] {
    const keys: string[] = [];
    let ordered = true;
    let respelled = false;
    let last = "";
    for (const key of Object.keys(value)) {
      if (Reflect.get(value, key) === undefined) continue;
      if (
        omitted !== undefined &&
        (key === "_id" || key === "_creationTime" || omitted.includes(key))
      )
        continue;
      const name = this.#spell(key);
      if (name !== key) respelled = true;
      // docs/spec/runtime/value.yaml, Encoded
      if (ordered && keys.length > 0 && last > name) ordered = false;
      last = name;
      keys.push(key);
    }
    // docs/spec/runtime/value.yaml, Names
    if (ordered) return keys;
    if (respelled) return keys.sort((a, b) => compare(this.#spell(a), this.#spell(b)));
    const sorted = this.#sorted;
    if (sorted !== undefined && Writer.#same(sorted.from, keys)) return sorted.to;
    const to = [...keys].sort();
    this.#sorted = { from: keys, to };
    return to;
  }

  static #same(this: void, a: readonly string[], b: readonly string[]): boolean {
    if (a.length !== b.length) return false;
    for (let at = 0; at < a.length; at++) if (a[at] !== b[at]) return false;
    return true;
  }

  #spell(text: string): string {
    const spelled = this.#spelled;
    return spelled === undefined ||
      text.length < LIMITS.shortestId ||
      text.length > LIMITS.longestId
      ? text
      : (spelled.get(text) ?? text);
  }

  private object(value: object, depth: number): void {
    const keys = this.keys(value);
    this.byte(Tag.OBJECT);
    this.count(keys.length);
    for (const key of keys) {
      this.field(this.#spell(key));
      this.nested(Reflect.get(value, key), depth + 1);
    }
  }

  /** {@link Names} */
  private field(key: string): void {
    const length = key.length;
    this.reserve(length + 8);
    const buffer = this.buffer;
    let at = this.at;
    let rest = length;
    for (; rest >= 0x80; rest = Math.floor(rest / 0x80)) buffer[at++] = (rest % 0x80) | 0x80;
    buffer[at++] = rest;
    for (let index = 0; index < length; index++) {
      const code = key.charCodeAt(index);
      if (code >= 0x80) {
        throw new EmbeddedInvalidArgumentError(
          `Field name ${key} has invalid character '${key[index]}': Field names can only contain non-control ASCII characters`,
        );
      }
      buffer[at++] = code;
    }
    this.at = at;
  }
}
