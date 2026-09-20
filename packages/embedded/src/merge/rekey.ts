/**
 * Carry a checkpoint's frames into another epoch; the pair of `crates/merge/src/rekey.rs`.
 *
 * A restore starts a new field generation on the history a revision kept. Every identity in that
 * history is epoch-independent, so the frames travel as they are; only the epoch each prelude
 * names and the context root digested over that epoch change. The deployment and every replica
 * rewrite the same bytes the same way, so the restored checkpoint hashes the same everywhere.
 */

import { claimedContextRoot } from "./context.js";
import { decodeFrame } from "./frame.js";
import { unhex } from "./identity.js";

const EPOCH_AT = 28;
const ROOT_AT = 36;

const readLength = (bytes: Uint8Array, at: number): number =>
  new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(at, false);

const rekeyFrame = (frame: Uint8Array, epoch: bigint): Uint8Array<ArrayBuffer> => {
  const { context } = decodeFrame(frame);
  const out = new Uint8Array(new ArrayBuffer(frame.length));
  out.set(frame);
  new DataView(out.buffer, out.byteOffset, out.byteLength).setBigUint64(EPOCH_AT, epoch, false);
  out.set(unhex(claimedContextRoot(epoch, context)), ROOT_AT);
  return out;
};

const isFrame = (bytes: Uint8Array): boolean => {
  try {
    decodeFrame(bytes);
    return true;
  } catch {
    return false;
  }
};

/** Rewrite one group frame, or a checkpoint of length-delimited frames, to `epoch`. */
export const rekeyUpdate = (bytes: Uint8Array, epoch: bigint): Uint8Array<ArrayBuffer> => {
  if (isFrame(bytes)) return rekeyFrame(bytes, epoch);
  const out = new Uint8Array(new ArrayBuffer(bytes.length));
  let at = 0;
  while (at < bytes.length) {
    if (at + 4 > bytes.length) throw new Error("merge checkpoint is truncated.");
    const length = readLength(bytes, at);
    if (at + 4 + length > bytes.length)
      throw new Error("merge checkpoint frame runs past its end.");
    out.set(bytes.subarray(at, at + 4), at);
    out.set(rekeyFrame(bytes.subarray(at + 4, at + 4 + length), epoch), at + 4);
    at += 4 + length;
  }
  return out;
};
