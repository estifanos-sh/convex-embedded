import { compareBytes } from "./identity.js";
import type { Priority } from "./model.js";

const encoder = new TextEncoder();

const surrogate = (unit: number): boolean => unit >= 0xd800 && unit <= 0xdfff;

/**
 * Two strings in the order of their UTF-8 bytes, without encoding either.
 *
 * Code-unit order is UTF-8 order except where a surrogate meets a unit above it, and a lone
 * surrogate encodes as U+FFFD; only a difference touching a surrogate falls back to the bytes.
 */
export const compareText = (left: string, right: string): number => {
  if (left === right) return 0;
  const length = Math.min(left.length, right.length);
  let at = 0;
  while (at < length && left.charCodeAt(at) === right.charCodeAt(at)) at += 1;
  const l = left.charCodeAt(at);
  const r = right.charCodeAt(at);
  if ((at > 0 && surrogate(left.charCodeAt(at - 1))) || surrogate(l) || surrogate(r)) {
    return compareBytes(encoder.encode(left), encoder.encode(right));
  }
  if (at === length) return left.length - right.length;
  return l - r;
};

/** Causal height, then actor bytes, then counter and ordinal: the one total order of operations. */
export const comparePriority = (left: Priority, right: Priority): number => {
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1;
  const actor = compareText(left[1], right[1]);
  if (actor !== 0) return actor;
  if (left[2] !== right[2]) return left[2] < right[2] ? -1 : 1;
  return left[3] < right[3] ? -1 : left[3] > right[3] ? 1 : 0;
};
