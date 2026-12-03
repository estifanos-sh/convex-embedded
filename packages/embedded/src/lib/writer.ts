import { commitTsPlaceholder } from "./commit";
import { compare } from "./compare";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "./error";
import { Tag } from "./tag";
import { LIMITS } from "./limits";
import { Minted } from "./minted";
import type { StoredMark } from "./mark";
import { Stored } from "./stored";

const encoder = new TextEncoder();
const TWO_POW_32 = 2 ** 32;
const MIN_INT64 = -(2n ** 63n);
const MAX_INT64 = 2n ** 63n - 1n;
const MIN_SAFE = BigInt(Number.MIN_SAFE_INTEGER);
const MAX_SAFE = BigInt(Number.MAX_SAFE_INTEGER);
const HOSTED = 2 + LIMITS.longestId;

/**
 * Where a writer's bytes live: `grow` answers a buffer of at least `needed` bytes that begins with
 * the `kept` bytes `buffer` began with. A room in memory another party moves (a WebAssembly
 * module's, which growing detaches) answers its buffer again when the writer's view went empty.
 */
export interface Room {
  grow(buffer: Uint8Array<ArrayBuffer>, kept: number, needed: number): Uint8Array<ArrayBuffer>;
}

/** The encoder of the call protocol (`crates/binding`): one growing buffer every value appends to. */
export class Writer {
  private buffer: Uint8Array<ArrayBuffer>;
  #view: DataView | undefined;
  private at = 0;
  /** Whether {@link stored} is writing, so a page's arrays and objects go as their records. */
  #runs = false;
  /** What {@link value} writes each string and field name it holds as, while it writes: hosted
   * ids alone, so text of any other length is never looked up. */
  #spelled: ReadonlyMap<string, string> | undefined;
  #hosted = 0;
  /** The last fields {@link keys} found out of order and none respelled, and their order, which
   * the next object of the same fields in the same order (a run's inserts of one literal) takes
   * again. */
  #sorted: { readonly from: readonly string[]; readonly to: readonly string[] } | undefined;

  constructor(
    capacity = 64,
    private readonly room?: Room,
  ) {
    this.buffer =
      room === undefined ? new Uint8Array(capacity) : room.grow(new Uint8Array(0), 0, capacity);
  }

  /** A view over the buffer, made when a float is first written: most messages hold none. */
  private get view(): DataView {
    return (this.#view ??= new DataView(
      this.buffer.buffer,
      this.buffer.byteOffset,
      this.buffer.length,
    ));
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

  /** A failure, answered as its message. */
  static failure(error: unknown): Uint8Array {
    const out = new Writer();
    out.byte(1);
    out.str(error instanceof Error ? error.message : String(error));
    return out.finish();
  }

  finish(): Uint8Array<ArrayBuffer> {
    this.reserve(0);
    return this.buffer.subarray(0, this.at);
  }

  /**
   * Zeroes the buffer where it lies, whatever was written to it since it was last cleared: the
   * room's buffer is asked for again should the module's memory have grown and detached the view.
   */
  wipe(): void {
    this.reserve(0);
    this.buffer.fill(0);
  }

  /** Empties the writer back to its first `length` bytes, keeping its buffer for what is written next. */
  clear(length = 0): void {
    this.at = length;
    if (length === 0) this.#hosted = 0;
  }

  /** The bytes written since the writer was last emptied. */
  get length(): number {
    return this.at;
  }

  get hosted(): number {
    return this.#hosted;
  }

  private reserve(bytes: number): void {
    const needed = this.at + bytes;
    // A room's buffer reads empty once the module's memory grew and detached it, so even a turn
    // with no inputs asks the room for its buffer again before `finish` slices it.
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
   * UTF-8 text behind its byte length, encoded in place. Text encodes to at least a byte per UTF-16
   * unit, so a byte a unit is reserved first, which ASCII fills exactly, and only the units
   * `encodeInto` could not fit reserve three bytes each: a room holding a frame grows by what the
   * frame wrote, not by three times its units. The prefix is sized for the unit count; only text
   * whose encoding needs a wider prefix than that moves forward to make room.
   */
  str(value: string): void {
    let at = this.at;
    const width = Writer.width(value.length);
    const start = at + width;
    this.reserve(width + value.length);
    let read = 0;
    let written = 0;
    for (;;) {
      const into = encoder.encodeInto(
        read === 0 ? value : value.slice(read),
        this.buffer.subarray(start + written),
      );
      read += into.read;
      written += into.written;
      if (read === value.length) break;
      this.at = start + written;
      this.reserve((value.length - read) * 3);
    }
    const wider = Writer.width(written) - width;
    if (wider > 0) {
      this.at = start + written;
      this.reserve(wider);
      this.buffer.copyWithin(start + wider, start, start + written);
    }
    const buffer = this.buffer;
    let rest = written;
    for (; rest >= 0x80; rest = Math.floor(rest / 0x80)) buffer[at++] = (rest % 0x80) | 0x80;
    buffer[at++] = rest;
    this.at = at + written;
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
   * and sixteen bytes (`Minted`), and an object's fields go in ascending UTF-8 order. Each string
   * and field name `spelling` holds, a hosted id, is written as the text it maps to, its fields in
   * that text's order.
   */
  value(value: unknown, spelling?: ReadonlyMap<string, string>): void {
    this.#spelled = spelling;
    try {
      this.nested(value, 0);
    } finally {
      this.#spelled = undefined;
    }
  }

  /**
   * A row's body as {@link value} writes the row, its fields but `_id`, `_creationTime` and those
   * `omitted` names left out, so no copy of the row is made to leave them out.
   */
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

  /**
   * {@link value}, each array or object a page answered (its `StoredMark` names its `source`)
   * written as its records (`Tag.RECORDS`), copied rather than encoded again, an array's
   * consecutive ones as one run. Only a collaborative field's write admits a run, which the store
   * expands as it reads the value (`Value::decode` in `crates/value`).
   */
  stored(value: unknown): void {
    this.#runs = true;
    try {
      this.nested(value, 0);
    } finally {
      this.#runs = false;
    }
  }

  /**
   * A written document: an object as {@link value} writes it, each top-level field `merged` names
   * written as {@link stored} writes it, since only a collaborative field's write admits a run.
   */
  document(value: object, merged: ReadonlySet<string>): void {
    const keys = this.keys(value);
    this.byte(Tag.OBJECT);
    this.count(keys.length);
    for (const key of keys) {
      this.field(key);
      this.#runs = merged.has(key);
      try {
        this.nested(Reflect.get(value, key), 1);
      } finally {
        this.#runs = false;
      }
    }
  }

  /**
   * The records `source` holds of `first` through `last`, `count` consecutive values a page
   * answered, as one run.
   */
  private run(source: Uint8Array, first: StoredMark, last: StoredMark, count: number): void {
    const rows = last.rowsEnd - first.rows;
    const text = last.textEnd - first.text;
    this.byte(Tag.RECORDS);
    this.count(count);
    this.count(rows);
    this.reserve(rows);
    this.buffer.set(source.subarray(first.rows, last.rowsEnd), this.at);
    this.at += rows;
    this.count(text);
    this.reserve(text);
    this.buffer.set(source.subarray(first.text, last.textEnd), this.at);
    this.at += text;
  }

  /** The mark of a value a page answered, whose records {@link stored} copies. */
  #page(value: unknown): StoredMark | undefined {
    if (typeof value !== "object" || value === null) return undefined;
    const mark = Stored.read(value);
    return mark?.source === undefined ? undefined : mark;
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
        if (this.#runs) {
          const page = this.#page(value);
          if (page?.source !== undefined) {
            this.run(page.source, page, page, 1);
            return;
          }
        }
        if (Array.isArray(value)) {
          this.byte(Tag.ARRAY);
          this.count(value.length);
          if (this.#runs) this.items(value, depth);
          else for (const item of value) this.nested(item, depth + 1);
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

  /** An array's items as {@link stored} writes them: each consecutive run of a page's as one. */
  private items(value: readonly unknown[], depth: number): void {
    let source: Uint8Array | undefined;
    let first: StoredMark | undefined;
    let last: StoredMark | undefined;
    let count = 0;
    for (const item of value) {
      const page = this.#page(item);
      const from = page?.source;
      if (
        page !== undefined &&
        from === source &&
        last !== undefined &&
        page.rows === last.rowsEnd &&
        page.text === last.textEnd
      ) {
        last = page;
        count += 1;
        continue;
      }
      if (source !== undefined && first !== undefined && last !== undefined)
        this.run(source, first, last, count);
      if (page !== undefined && from !== undefined) {
        source = from;
        first = page;
        last = page;
        count = 1;
      } else {
        source = undefined;
        first = undefined;
        last = undefined;
        count = 0;
        this.nested(item, depth + 1);
      }
    }
    if (source !== undefined && first !== undefined && last !== undefined)
      this.run(source, first, last, count);
  }

  /** The object's present fields in the order an object writes their names, a {@link body}'s
   * system fields and `omitted` left out. */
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
      // A stored object holds its fields in ascending order already, so most need no sort.
      if (ordered && keys.length > 0 && last > name) ordered = false;
      last = name;
      keys.push(key);
    }
    // Field names are ASCII (`field`), whose code unit order is UTF-8 byte order.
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

  /**
   * A field name behind its byte length. Convex holds every field name to non-control ASCII
   * (convex-js `validateObjectField`), so its code units are its bytes, copied one by one; a unit
   * past ASCII is refused in Convex's words.
   */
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
