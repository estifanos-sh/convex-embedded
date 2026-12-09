import type { Value as ConvexValue } from "convex/values";

import { EmbeddedInvariantError } from "./error";
import { commitTsPlaceholder } from "./commit";
import { Tag } from "./tag";
import { LIMITS } from "./limits";
import { Minted } from "./minted";

const decoder = new TextDecoder("utf-8", { fatal: true });
const TWO_POW_32 = 2 ** 32;
const TWO_POW_35 = 2 ** 35;
/** The high groups below which a zigzag value is a safe integer: under 2^53 in all. */
const SAFE_HIGH = 2 ** 18;

/**
 * What kind of wrong a refused byte string is (`Fault` in `crates/value`), which a codec with its
 * own refusal vocabulary names in its own words by overriding {@link Reader.fault}.
 */
export type Fault = "truncated" | "nonCanonical" | "overflow" | "trailing" | "malformed";

/**
 * The decoder of the call protocol (`crates/binding`) over one message. It admits only the
 * canonical encoding the Rust reader does, and reads bytes as views of the message, not copies.
 */
export class Reader {
  #view: DataView | undefined;
  private at = 0;
  /** The halves of the last 64-bit varint {@link wide} read, 35 bits low and the rest high. */
  #low = 0;
  #high = 0;
  /** A run's strings once it read them, none before. */
  #text: Text | undefined;
  /** Field names read so far by their hash, so a name every row repeats is built once. */
  #names = new Map<number, string>();
  #spots: Spot[] = [];

  /** `see` is handed each string {@link value} reads, as it is read, and picks out the spotted. */
  constructor(
    private readonly message: Uint8Array,
    private readonly see?: (text: string) => boolean,
  ) {}

  /** Where each string `see` picked out stands in what {@link value} read, in reading order. */
  get spots(): readonly Spot[] {
    return this.#spots;
  }

  /**
   * Places the spot of a string just read at `holder[key]`. A string is a leaf, so a spot still
   * unplaced is the last one, of the value just read, and its container places it.
   */
  private place(holder: unknown[] | Record<string, unknown>, key: number | string): void {
    const last = this.#spots[this.#spots.length - 1];
    if (last === undefined || last.holder !== undefined) return;
    last.holder = holder;
    last.key = key;
  }

  /** A view over the message, made when a float is first read: most messages hold none. */
  private get view(): DataView {
    const { message } = this;
    return (this.#view ??= new DataView(message.buffer, message.byteOffset, message.byteLength));
  }

  refuse(expected: string): never {
    throw new EmbeddedInvariantError(`binding message: expected ${expected} at byte ${this.at}`);
  }

  /** Refuses bytes that are `fault`: a malformed message, unless a codec names it otherwise. */
  protected fault(_fault: Fault, expected: string): never {
    return this.refuse(expected);
  }

  finish(): void {
    if (this.at !== this.message.length) this.fault("trailing", "the end of the message");
  }

  /** Everything not yet read, as a view. */
  get rest(): Uint8Array {
    return this.message.subarray(this.at);
  }

  /** The next `count` bytes, as a view of the message. */
  take(count: number): Uint8Array {
    if (this.at + count > this.message.length)
      this.fault("truncated", "the bytes a field declares");
    const slice = this.message.subarray(this.at, this.at + count);
    this.at += count;
    return slice;
  }

  get done(): boolean {
    return this.at === this.message.length;
  }

  /** The length of a nested part, read, and where it ends. */
  part(): number {
    const length = this.count();
    return this.at + length;
  }

  byte(): number {
    if (this.at >= this.message.length) this.fault("truncated", "a byte");
    return this.message[this.at++];
  }

  bool(): boolean {
    const byte = this.byte();
    if (byte > 1) this.refuse("a boolean");
    return byte === 1;
  }

  /**
   * An unsigned varint as `crates/value` reads one: minimal LEB128 within 64 bits. A value past
   * 2^53 comes back inexact, for a caller that bounds it lower to refuse.
   */
  private varint(): number {
    this.wide();
    return this.#high * TWO_POW_35 + this.#low;
  }

  u32(): number {
    const value = this.varint();
    if (value >= TWO_POW_32) this.fault("overflow", "a 32-bit unsigned integer");
    return value;
  }

  count(): number {
    const count = this.varint();
    if (count > this.message.length - this.at)
      this.fault("truncated", "a count within the message");
    return count;
  }

  tag(variants: number): number {
    const tag = this.varint();
    if (tag >= variants) this.refuse("a declared variant");
    return tag;
  }

  /** A zigzag integer that must be safe: the low group carries the sign and six bits. */
  i64(): number {
    const low = this.byte();
    const rest = low < 0x80 ? 0 : this.continued();
    const magnitude = rest * 0x40 + ((low & 0x7f) >> 1);
    if (!Number.isSafeInteger(magnitude)) this.refuse("a safe integer");
    return low & 1 ? -magnitude - 1 : magnitude;
  }

  private continued(): number {
    const start = this.at;
    const rest = this.varint();
    if (rest === 0) this.fault("nonCanonical", "a varint without trailing zero groups");
    if (this.at - start > 7) this.refuse("a safe integer");
    return rest;
  }

  /**
   * The one LEB128 loop: a 64-bit varint's groups, gathered as numbers into {@link #low} and
   * {@link #high}, five groups to a half. Hermes allocates for every BigInt operation, so a value
   * that fits a safe integer is decoded without one.
   */
  private wide(): void {
    let low = 0;
    let high = 0;
    let scale = 1;
    for (let group = 0; group < 10; group++) {
      const byte = this.byte();
      if (group === 9 && byte > 1) this.fault("overflow", "a varint within 64 bits");
      if (group < 5) low += (byte & 0x7f) * scale;
      else high += (byte & 0x7f) * scale;
      if (byte < 0x80) {
        if (byte === 0 && group > 0)
          this.fault("nonCanonical", "a varint without trailing zero groups");
        this.#low = low;
        this.#high = high;
        return;
      }
      scale = group === 4 ? 1 : scale * 0x80;
    }
  }

  /** An unsigned 64-bit varint. */
  u64(): bigint {
    this.wide();
    const low = this.#low;
    const high = this.#high;
    return high < SAFE_HIGH ? BigInt(high * TWO_POW_35 + low) : (BigInt(high) << 35n) | BigInt(low);
  }

  /** A zigzag 64-bit integer. */
  bigint(): bigint {
    this.wide();
    const low = this.#low;
    const high = this.#high;
    if (high < SAFE_HIGH) {
      const zigzag = high * TWO_POW_35 + low;
      return BigInt(zigzag % 2 === 0 ? zigzag / 2 : -(zigzag + 1) / 2);
    }
    const zigzag = (BigInt(high) << 35n) | BigInt(low);
    return (zigzag >> 1n) ^ -(zigzag & 1n);
  }

  f64(): number {
    if (this.at + 8 > this.message.length) this.fault("truncated", "an 8-byte float");
    const value = this.view.getFloat64(this.at, true);
    this.at += 8;
    return value;
  }

  /** The next bytes as a view of the message: valid while the message is. */
  bytes(): Uint8Array {
    const length = this.count();
    const slice = this.message.subarray(this.at, this.at + length);
    this.at += length;
    return slice;
  }

  str(): string {
    const start = this.at;
    const length = this.count();
    const from = this.at;
    const end = from + length;
    this.at = end;
    return this.text(from, end, start);
  }

  /** A string of the run's text: its length in UTF-8 bytes and in UTF-16 units, then its text. */
  string(): string {
    const bytes = this.varint();
    const units = this.varint();
    const text = this.#text;
    if (text === undefined) return this.refuse("a string within the page's text");
    const from = text.cursor;
    const end = from + units;
    if (end > text.value.length || bytes > text.unread || units > bytes)
      this.refuse("a string within the page's text");
    text.cursor = end;
    text.unread -= bytes;
    return text.value.substring(from, end);
  }

  /** The text of a string tagged at `start`, which no minted id spells: `Tag.ID` writes those. */
  private plain(start: number): string {
    const text = this.str();
    if (Minted.split(text) >= 0) {
      this.at = start;
      this.fault("nonCanonical", "a minted id behind its own tag");
    }
    return text;
  }

  /** The text of the id that follows `Tag.ID`: its table, then its sixteen bytes. */
  private minted(): string {
    const from = this.at;
    const table = this.str();
    if (!Minted.table(table)) {
      this.at = from;
      this.fault("nonCanonical", "a minted id's table");
    }
    const text = Minted.text(table, this.take(16));
    return text;
  }

  /**
   * A field name, which Convex holds to non-control ASCII (convex-js `validateObjectField`), so
   * each byte is its code unit and code unit order is the byte order keys are written in; a byte
   * past ASCII is refused.
   */
  name(): string {
    const start = this.at;
    const length = this.count();
    const message = this.message;
    const from = this.at;
    const end = from + length;
    if (end > message.length) this.fault("truncated", "a field name's bytes");
    let hash = length;
    for (let index = from; index < end; index++) {
      const byte = message[index];
      if (byte >= 0x80) {
        this.at = start;
        this.fault("malformed", "a field name in ASCII");
      }
      hash = (Math.imul(hash, 31) + byte) | 0;
    }
    this.at = end;
    const held = this.#names.get(hash);
    if (held !== undefined && held.length === length) {
      let same = true;
      for (let index = 0; same && index < length; index++)
        same = held.charCodeAt(index) === message[from + index];
      if (same) return held;
    }
    let text = "";
    for (let index = from; index < end; index++) text += String.fromCharCode(message[index]);
    this.#names.set(hash, text);
    return text;
  }

  private text(from: number, end: number, start: number): string {
    try {
      return decoder.decode(this.message.subarray(from, end));
    } catch {
      this.at = start;
      return this.refuse("UTF-8 text");
    }
  }

  list<T>(read: () => T): T[] {
    const count = this.count();
    const values: T[] = [];
    for (let index = 0; index < count; index++) values.push(read());
    return values;
  }

  map<T>(read: () => T): Record<string, T> {
    const count = this.count();
    const values: Record<string, T> = {};
    let last: Uint8Array | undefined;
    for (let index = 0; index < count; index++) {
      const start = this.at;
      const key = this.bytes();
      if (last !== undefined && compareBytes(last, key) >= 0) {
        this.at = start;
        this.fault("nonCanonical", "map keys in ascending order");
      }
      last = key;
      this.at = start;
      put(values, this.str(), read());
    }
    return values;
  }

  /** A Convex value in the one encoding `crates/value` writes; see `Value` there. */
  value(): ConvexValue {
    return this.nested(0);
  }

  /** A Convex object's fields, each behind its {@link name}, in ascending order. */
  private object(depth: number): Record<string, ConvexValue> {
    const count = this.count();
    const values: Record<string, ConvexValue> = {};
    let last: string | undefined;
    for (let index = 0; index < count; index++) {
      const start = this.at;
      const key = this.name();
      if (last !== undefined && last >= key) {
        this.at = start;
        this.fault("nonCanonical", "map keys in ascending order");
      }
      last = key;
      put(values, key, this.nested(depth + 1));
      this.place(values, key);
    }
    return values;
  }

  /**
   * Appends the values of the `Tag.RECORDS` run at the reader, past its tag, to `out`: at most
   * `room` of them, each `read` as a page's records hold one, its strings' text the run's own.
   * Answers how many it held.
   */
  private run(room: number, out: ConvexValue[], read: (run: Reader) => ConvexValue): number {
    const start = this.at;
    const count = this.count();
    if (count === 0 || count > room) {
      this.at = start;
      this.refuse("a run of values within its array");
    }
    const run = new Reader(this.bytes(), this.see);
    run.#names = this.#names;
    run.#spots = this.#spots;
    const from = this.at;
    const text = this.bytes();
    let value: string;
    try {
      value = decoder.decode(text);
    } catch {
      this.at = from;
      return this.refuse("UTF-8 text");
    }
    const strings: Text = { value, cursor: 0, unread: text.length };
    run.#text = strings;
    for (let index = 0; index < count; index++) {
      out.push(read(run));
      this.place(out, out.length - 1);
    }
    run.finish();
    if (strings.cursor !== value.length || strings.unread !== 0)
      run.refuse("a run's text read whole by its records");
    return count;
  }

  private nested(depth: number): ConvexValue {
    const start = this.at;
    const tag = this.byte();
    switch (tag) {
      case Tag.NULL:
        return null;
      case Tag.INT64:
        return this.bigint();
      case Tag.FLOAT64: {
        const at = this.at;
        const value = this.f64();
        if (
          Number.isNaN(value) &&
          (this.view.getUint32(at, true) !== 0 ||
            this.view.getUint32(at + 4, true) !== Tag.NAN_HIGH)
        ) {
          this.at = at;
          this.refuse("a canonical NaN");
        }
        return value;
      }
      case Tag.FALSE:
        return false;
      case Tag.TRUE:
        return true;
      case Tag.STRING: {
        const text = this.#text === undefined ? this.plain(start) : this.string();
        if (this.see?.(text) === true) this.#spots.push({ holder: undefined, key: 0, text });
        return text;
      }
      case Tag.ID:
        return this.minted();
      case Tag.BYTES:
        return this.bytes().slice().buffer;
      case Tag.ARRAY:
      case Tag.OBJECT:
        if (depth >= LIMITS.valueNesting) {
          this.at = start;
          this.refuse("a value nested within the depth limit");
        }
        if (tag === Tag.ARRAY) {
          const count = this.count();
          const items: ConvexValue[] = [];
          while (items.length < count) {
            if (this.message[this.at] === Tag.RECORDS) {
              this.at += 1;
              this.run(count - items.length, items, (run) => run.nested(depth + 1));
            } else {
              items.push(this.nested(depth + 1));
              this.place(items, items.length - 1);
            }
          }
          return items;
        }
        return this.object(depth);
      case Tag.COMMIT_TS:
        return commitTsPlaceholder;
      case Tag.RECORDS: {
        const one: ConvexValue[] = [];
        if (this.run(1, one, (run) => run.nested(depth)) !== 1) {
          this.at = start;
          this.refuse("a run of one value standing as a value");
        }
        const last = this.#spots[this.#spots.length - 1];
        if (last?.holder === one) last.holder = undefined;
        return one[0] ?? null;
      }
      default:
        this.at = start;
        return this.refuse("a value tag");
    }
  }
}

/**
 * Where a string a reader's `see` picked out stands in the value read: at `holder[key]`, or the
 * value itself while `holder` is undefined.
 */
export interface Spot {
  holder: unknown[] | Record<string, unknown> | undefined;
  key: number | string;
  readonly text: string;
}

/**
 * A run's strings (`data::Records` in `crates/storage`), how far its values have read them, and
 * how many of their UTF-8 bytes they have not.
 */
interface Text {
  readonly value: string;
  cursor: number;
  unread: number;
}

/** Stores a decoded key as an own data property, never through the `__proto__` accessor. */
export function put<T>(target: Record<string, T>, key: string, value: T): void {
  if (key === "__proto__") {
    Object.defineProperty(target, key, {
      value,
      writable: true,
      enumerable: true,
      configurable: true,
    });
  } else {
    target[key] = value;
  }
}

function compareBytes(left: Uint8Array, right: Uint8Array): number {
  const length = Math.min(left.length, right.length);
  for (let index = 0; index < length; index++) {
    const difference = left[index] - right[index];
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
}
