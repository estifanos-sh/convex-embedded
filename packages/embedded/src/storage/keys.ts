import { isPendingCommitTsColumn, type ColValue, type ColValues } from "./types";

/**
 * The order key encoding for index columns, and the frame the commit path ships it in.
 *
 * @remarks
 * `decode_encoded_col_keys` in `crates/node/src/lib.rs` is the reader for this frame: a
 * little-endian `u32` column count, then each key as a little-endian `u32` length followed by its
 * bytes. The store compares those bytes directly, so the encoding has to place the collation in
 * the bytes themselves — a leading type tag orders the types against each other, and the numeric
 * tags fold sign and float bits into unsigned big-endian so that byte order is value order.
 */

/** The frame for a column list of length zero, which the data-only commit path ships unchanged. */
export const EMPTY_ENCODED_COL_KEYS = new Uint8Array([0, 0, 0, 0]);

const KEY_ENCODER = new TextEncoder();
const SIGN_BIT = 1n << 63n;
const U64_MASK = (1n << 64n) - 1n;
const FLOAT_SCRATCH = new ArrayBuffer(8);
const FLOAT_VIEW = new DataView(FLOAT_SCRATCH);

export function encodeColKeys(cols: ColValues): Uint8Array {
  const entries = Array.isArray(cols) ? cols : Object.entries(cols);
  const keys = entries.map(([, value]) => encodeColKey(value));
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
  if (isPendingCommitTsColumn(value)) {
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
