import { concat } from "./identity.js";
import { refuse } from "./refusal.js";
import { Reader, type Fault } from "../lib/reader";
import { Writer } from "../lib/writer";

export const u8 = (value: number): Uint8Array => Uint8Array.of(value);

export const u16be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value, false);
  return bytes;
};

export const u32be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value, false);
  return bytes;
};

export const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

/** Minimal LEB128 — the same spelling the decoder accepts and no other. */
export const vu32 = (value: number): Uint8Array => Writer.encode((out) => out.u32(value), 5);

/** Minimal LEB128 of a `u64`. */
export const vu64 = (value: bigint): Uint8Array => Writer.encode((out) => out.u64(value), 10);

export const framed = (bytes: Uint8Array): Uint8Array =>
  Writer.encode((out) => out.bytes(bytes), bytes.length + 5);

/** Absent is one byte; present is its marker and the value. No third spelling. */
export const optional = (value: Uint8Array | null): Uint8Array =>
  value === null ? u8(0x00) : concat(u8(0x01), value);

/** What each fault of a merge codec's bytes is, in the refusal vocabulary both engines share. */
const FAULTS: Record<Fault, string> = {
  truncated: "truncated",
  nonCanonical: "nonCanonical",
  overflow: "limitExceeded",
  trailing: "trailingBytes",
  malformed: "nonCanonical",
};

/** The shared reader, refusing in a merge codec's words, as `bytes::Cursor` in `crates/merge`. */
export class ByteReader extends Reader {
  protected override fault(fault: Fault): never {
    return refuse(FAULTS[fault]);
  }

  /** Copied, never a view: a decoded value must not alias the buffer it was read from. */
  override take(count: number): Uint8Array {
    return super.take(count).slice();
  }
}
