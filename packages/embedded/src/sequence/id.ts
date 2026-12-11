/** {@link WriterLaw} {@link Owner} {@link Counter} */
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Tie } from "./chunk/tie";
import type {
  Counter,
  Owner,
  Writer as WriterLaw,
  Named,
} from "../../../../docs/spec/fields/ids.yaml";
import type { Cycle } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Head } from "../../../../docs/spec/fields/merge.yaml";

export const WRITER = 17;
export const ID = 25;
/** {@link WriterLaw} */
export const REPLICA = 0x03;
/** {@link WriterLaw} */
const DEPLOYMENT = 0x02;

const URL = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const DIGITS = new Int8Array(128).fill(-1);
for (let at = 0; at < URL.length; at++) DIGITS[URL.charCodeAt(at)] = at;

export class Writer {
  readonly hex: string;
  #tie: Tie | undefined;

  constructor(readonly bytes: Uint8Array) {
    this.hex = Hex.encode(bytes);
  }

  /** {@link Named} */
  get tie(): Tie {
    this.#tie ??= Tie.decode(this.bytes, 1);
    return this.#tie;
  }

  /** {@link Owner} */
  static replica(replica: string): Writer {
    const digest = new Hasher(Domain.AUTHOR).text(replica).finish();
    const bytes = new Uint8Array(WRITER);
    bytes[0] = REPLICA;
    bytes.set(digest.subarray(0, 16), 1);
    return new Writer(bytes);
  }

  /** {@link WriterLaw} */
  static deployment(): Writer {
    const bytes = new Uint8Array(WRITER);
    bytes[0] = DEPLOYMENT;
    return new Writer(bytes);
  }

  /** {@link Head} */
  static head(writer: Writer, counter: number): Writer {
    const at = new Uint8Array(8);
    new DataView(at.buffer).setBigUint64(0, BigInt(counter));
    const digest = new Hasher(Domain.AUTHOR).text("head").bytes(writer.bytes).fixed(at).finish();
    const bytes = new Uint8Array(WRITER);
    bytes[0] = DEPLOYMENT;
    bytes.set(digest.subarray(0, 16), 1);
    return new Writer(bytes);
  }

  /** {@link Cycle} */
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

/** {@link Counter} */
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
    if (high >= 0x20_0000) return undefined;
    return new Id(
      new Writer(bytes.slice(0, WRITER)),
      high * 0x1_0000_0000 + view.getUint32(WRITER + 4),
    );
  }

  get key(): string {
    return `${this.writer.hex}:${this.clock}`;
  }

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

  precedes(next: Id): boolean {
    return this.clock + 1 === next.clock && this.writer.equals(next.writer);
  }

  static compare(a: Id, b: Id): number {
    if (a.writer.hex !== b.writer.hex) return a.writer.hex < b.writer.hex ? -1 : 1;
    return a.clock - b.clock;
  }
}
