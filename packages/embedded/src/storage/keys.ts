import type { ColValue, ColValues } from "./types";

const KEY_ENCODER = new TextEncoder();
const SIGN_BIT = 1n << 63n;
const U64_MASK = (1n << 64n) - 1n;
const FLOAT_SCRATCH = new ArrayBuffer(8);
const FLOAT_VIEW = new DataView(FLOAT_SCRATCH);

/** Index column values in the store's own byte collation, framed as one length-prefixed key set. */
export const EMPTY_COL_KEYS = new Uint8Array([0, 0, 0, 0]);

export function encodeColKeys(cols: ColValues): Uint8Array {
  return frame((Array.isArray(cols) ? cols : Object.entries(cols)).map(([, value]) => value));
}

function frame(values: ColValue[]): Uint8Array {
  const keys = values.map(encodeColKey);
  let total = 4;
  for (const key of keys) total += 4 + key.length;
  const out = new Uint8Array(total);
  const view = new DataView(out.buffer);
  let offset = 0;
  view.setUint32(offset, keys.length, true);
  offset += 4;
  for (const key of keys) {
    view.setUint32(offset, key.length, true);
    offset += 4;
    out.set(key, offset);
    offset += key.length;
  }
  return out;
}

function encodeColKey(value: ColValue): Uint8Array {
  if (typeof value === "object" && value !== null) {
    throw new Error("commit timestamp columns require the generic storage commit path");
  }
  if (value === undefined) return new Uint8Array([0x00]);
  if (value === null) return new Uint8Array([0x01]);
  if (typeof value === "bigint") {
    const out = new Uint8Array(9);
    out[0] = 0x02;
    writeU64BE(out, 1, BigInt.asUintN(64, value) ^ SIGN_BIT);
    return out;
  }
  if (typeof value === "number") {
    FLOAT_VIEW.setFloat64(0, value, false);
    const bits = FLOAT_VIEW.getBigUint64(0, false);
    const key = (bits & SIGN_BIT) !== 0n ? ~bits & U64_MASK : bits ^ SIGN_BIT;
    const out = new Uint8Array(9);
    out[0] = 0x03;
    writeU64BE(out, 1, key);
    return out;
  }
  if (typeof value === "boolean") return new Uint8Array([0x04, value ? 1 : 0]);
  const text = KEY_ENCODER.encode(value);
  const out = new Uint8Array(1 + text.length);
  out[0] = 0x05;
  out.set(text, 1);
  return out;
}

function writeU64BE(out: Uint8Array, offset: number, value: bigint): void {
  for (let index = 7; index >= 0; index -= 1) {
    out[offset + index] = Number(value & 0xffn);
    value >>= 8n;
  }
}
