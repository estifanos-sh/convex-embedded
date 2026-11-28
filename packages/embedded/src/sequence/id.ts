/**
 * Identities ({@link Owner}): a writer is a namespace byte and a 16-byte
 * author id, and an id (a scalar, a list item or tree node, a record) is its writer and a u64 of
 * that writer's: its clock, or its counter. An application reads a list item's or tree node's id as
 * `_id`, the 25 bytes in base64url without padding. `crates/sequence/src/id.rs` is the same.
 */
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Tie } from "./chunk/tie";
import type {
  Counter,
  Deployed,
  Owner,
  Writer as WriterLaw,
} from "../../../../docs/spec/fields/ids.yaml";

export const WRITER = 17;
export const ID = 25;
/** {@link WriterLaw} */
export const REPLICA = 0x03;
/** {@link WriterLaw} */
const DEPLOYMENT = 0x02;

const URL = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
/** Each base64url digit's value by its character code, −1 for any other character. */
const DIGITS = new Int8Array(128).fill(-1);
for (let at = 0; at < URL.length; at++) DIGITS[URL.charCodeAt(at)] = at;

export class Writer {
  readonly hex: string;
  #tie: Tie | undefined;

  constructor(readonly bytes: Uint8Array) {
    this.hex = Hex.encode(bytes);
  }

  /** Its tie, which every place it mints carries, one value however often it is read
   * (`chunk/tie.ts`). */
  get tie(): Tie {
    this.#tie ??= Tie.decode(this.bytes, 1);
    return this.#tie;
  }

  /**
   * A replica's writer: `0x03 ‖ H(author, lp(replicaId))[..16]`. It names no deployment, so a
   * store authors before it learns which one it replicates with.
   */
  static replica(replica: string): Writer {
    const digest = new Hasher(Domain.AUTHOR).text(replica).finish();
    const bytes = new Uint8Array(WRITER);
    bytes[0] = REPLICA;
    bytes.set(digest.subarray(0, 16), 1);
    return new Writer(bytes);
  }

  /** The deployment's writer, under which Head entries are named and its own rows mint ({@link Deployed}). */
  static deployment(): Writer {
    const bytes = new Uint8Array(WRITER);
    bytes[0] = DEPLOYMENT;
    return new Writer(bytes);
  }

  /**
   * The writer a Head of `writer`'s record `counter` mints under, from clock 0:
   * `0x02 ‖ H(author, lp("head") ‖ lp(writer) ‖ u64be(counter))[..16]`. Its ids are fixed when
   * the push compiles it, before the sequencer places it.
   */
  static head(writer: Writer, counter: number): Writer {
    const at = new Uint8Array(8);
    new DataView(at.buffer).setBigUint64(0, BigInt(counter));
    const digest = new Hasher(Domain.AUTHOR).text("head").bytes(writer.bytes).fixed(at).finish();
    const bytes = new Uint8Array(WRITER);
    bytes[0] = DEPLOYMENT;
    bytes.set(digest.subarray(0, 16), 1);
    return new Writer(bytes);
  }

  /**
   * The writer a tree move's placement `key` is put back under when the cycle law reverts it, at
   * clock 0: `0x02 ‖ H(author, lp("revert") ‖ lp(key))[..16]`. A placement is reverted at most
   * once, so the key it puts back is fresh.
   */
  static revert(key: Id): Writer {
    const digest = new Hasher(Domain.AUTHOR).text("revert").bytes(key.bytes).finish();
    const bytes = new Uint8Array(WRITER);
    bytes[0] = DEPLOYMENT;
    bytes.set(digest.subarray(0, 16), 1);
    return new Writer(bytes);
  }

  static decode(bytes: Uint8Array): Writer | undefined {
    return bytes.length === WRITER ? new Writer(bytes.slice()) : undefined;
  }

  equals(other: Writer): boolean {
    return this.hex === other.hex;
  }
}

/**
 * `writer ‖ u64be(clock)`: an element named by its writer's clock, which the writer's replica
 * advances by one for each scalar or item it mints, across its records and fields
 * ({@link Counter}), so a typed run is id-consecutive; or a record named by its
 * writer's counter.
 */
export class Id {
  constructor(
    readonly writer: Writer,
    readonly clock: number,
  ) {}

  get bytes(): Uint8Array {
    const out = new Uint8Array(ID);
    out.set(this.writer.bytes, 0);
    const view = new DataView(out.buffer);
    view.setUint32(WRITER, Math.floor(this.clock / 0x1_0000_0000));
    view.setUint32(WRITER + 4, this.clock >>> 0);
    return out;
  }

  static decode(bytes: Uint8Array): Id | undefined {
    if (bytes.length !== ID) return undefined;
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const high = view.getUint32(WRITER);
    // A clock past 2^53 has a high word past 2^21.
    if (high >= 0x20_0000) return undefined;
    return new Id(
      new Writer(bytes.slice(0, WRITER)),
      high * 0x1_0000_0000 + view.getUint32(WRITER + 4),
    );
  }

  /** The id as text: its writer's hex and its clock, a map key no two ids share. */
  get key(): string {
    return `${this.writer.hex}:${this.clock}`;
  }

  /** `_id`: the 25 bytes in base64url without padding. */
  get text(): string {
    const bytes = this.bytes;
    let out = "";
    for (let at = 0; at < ID; at += 3) {
      const a = bytes[at] ?? 0;
      const b = bytes[at + 1] ?? 0;
      const c = bytes[at + 2] ?? 0;
      const left = ID - at;
      out += (URL[a >> 2] ?? "") + (URL[((a & 3) << 4) | (b >> 4)] ?? "");
      if (left > 1) out += URL[((b & 15) << 2) | (c >> 6)] ?? "";
      if (left > 2) out += URL[c & 63] ?? "";
    }
    return out;
  }

  /** The id an application's `_id` spells, in its one spelling, or `undefined`. */
  static parse(text: string): Id | undefined {
    if (text.length !== 34) return undefined;
    const digit = (at: number): number => DIGITS[text.charCodeAt(at)] ?? -1;
    const bytes = new Uint8Array(ID);
    let at = 0;
    for (let index = 0; index < text.length; index += 4) {
      const count = Math.min(4, text.length - index);
      const a = digit(index);
      const b = digit(index + 1);
      const c = count > 2 ? digit(index + 2) : 0;
      const d = count > 3 ? digit(index + 3) : 0;
      if (a < 0 || b < 0 || c < 0 || d < 0) return undefined;
      bytes[at++] = (a << 2) | (b >> 4);
      if (count > 2) bytes[at++] = ((b & 15) << 4) | (c >> 2);
      else if ((b & 15) !== 0) return undefined;
      if (count > 3) bytes[at++] = ((c & 3) << 6) | d;
    }
    return Id.decode(bytes);
  }

  add(by: number): Id {
    return new Id(this.writer, this.clock + by);
  }

  equals(other: Id | undefined): boolean {
    return other !== undefined && this.clock === other.clock && this.writer.equals(other.writer);
  }

  /** Whether `next` is the id right after this one in its writer's clock. */
  precedes(next: Id): boolean {
    return this.clock + 1 === next.clock && this.writer.equals(next.writer);
  }

  /** Ids as Rust orders their 25 bytes: by writer, then clock. */
  static compare(a: Id, b: Id): number {
    if (a.writer.hex !== b.writer.hex) return a.writer.hex < b.writer.hex ? -1 : 1;
    return a.clock - b.clock;
  }
}
