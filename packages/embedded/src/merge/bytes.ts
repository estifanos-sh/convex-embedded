import { concat } from "./identity.js";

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
export const vu32 = (value: number): Uint8Array => {
  const bytes: number[] = [];
  let rest = value;
  do {
    const byte = rest & 0x7f;
    rest >>>= 7;
    bytes.push(rest === 0 ? byte : byte | 0x80);
  } while (rest !== 0);
  return Uint8Array.from(bytes);
};

export const framed = (bytes: Uint8Array): Uint8Array => concat(vu32(bytes.length), bytes);

/** Absent is one byte; present is its marker and the value. No third spelling. */
export const optional = (value: Uint8Array | null): Uint8Array =>
  value === null ? u8(0x00) : concat(u8(0x01), value);
