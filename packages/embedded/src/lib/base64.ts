import { EmbeddedInvalidArgumentError } from "./error";
import type { Scoped } from "../../../../docs/spec/queries/pagination.yaml";

const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

export function base64(bytes: Uint8Array): string {
  let out = "";
  for (let at = 0; at < bytes.length; at += 3) {
    const triple = bytes
      .subarray(at, at + 3)
      .reduce((bits, byte, index) => bits | (byte << (16 - 8 * index)), 0);
    const width = Math.min(3, bytes.length - at);
    out += BASE64.charAt((triple >> 18) & 0x3f) + BASE64.charAt((triple >> 12) & 0x3f);
    out += width > 1 ? BASE64.charAt((triple >> 6) & 0x3f) : "=";
    out += width > 2 ? BASE64.charAt(triple & 0x3f) : "=";
  }
  return out;
}

const DIGITS = new Int8Array(128).fill(-1);
for (let index = 0; index < BASE64.length; index++) DIGITS[BASE64.charCodeAt(index)] = index;

export function unbase64(value: string): Uint8Array<ArrayBuffer> {
  const length = value.length;
  if (length % 4 !== 0) throw new EmbeddedInvalidArgumentError("Invalid base64");
  const padding = value.endsWith("==") ? 2 : value.endsWith("=") ? 1 : 0;
  const bytes = new Uint8Array((length / 4) * 3 - padding);
  let offset = 0;
  const digit = (at: number): number => {
    const code = value.charCodeAt(at);
    const found = code < 128 ? DIGITS[code] : -1;
    if (found === undefined || found < 0) throw new EmbeddedInvalidArgumentError("Invalid base64");
    return found;
  };
  const body = length - padding;
  for (let at = 0; at < length; at += 4) {
    const a = digit(at);
    const b = digit(at + 1);
    const c = at + 2 < body ? digit(at + 2) : 0;
    const d = at + 3 < body ? digit(at + 3) : 0;
    if ((at + 2 >= body && value[at + 2] !== "=") || (at + 3 >= body && value[at + 3] !== "="))
      throw new EmbeddedInvalidArgumentError("Invalid base64");
    const triple = (a << 18) | (b << 12) | (c << 6) | d;
    if (offset < bytes.length) bytes[offset++] = triple >> 16;
    if (offset < bytes.length) bytes[offset++] = triple >> 8;
    if (offset < bytes.length) bytes[offset++] = triple;
  }
  return bytes;
}

/** {@link Scoped} */
export function base64url(text: string): string {
  return base64(new TextEncoder().encode(text))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
}

export function unbase64url(encoded: string): string {
  const standard = encoded.replaceAll("-", "+").replaceAll("_", "/");
  return new TextDecoder().decode(
    unbase64(standard.padEnd(Math.ceil(standard.length / 4) * 4, "=")),
  );
}
