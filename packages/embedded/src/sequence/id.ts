import { WRITER } from "./writer";
/** {@link Owner} {@link Counter} */
import { Writer } from "./writer";
import type { Counter, Owner } from "../../../../docs/spec/fields/ids.yaml";

export const ID = 25;

const URL = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const DIGITS = new Int8Array(128).fill(-1);
for (let at = 0; at < URL.length; at++) DIGITS[URL.charCodeAt(at)] = at;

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
