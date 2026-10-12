import { Hex } from "./digest";
export function randomId(prefix: string): string {
  const crypto = globalThis.crypto;
  const uuid = crypto?.randomUUID?.();
  if (uuid) return `${prefix}:${uuid}`;
  const bytes = new Uint8Array(16);
  crypto?.getRandomValues?.(bytes);
  const random = bytes.some((byte) => byte !== 0)
    ? Hex.encode(bytes)
    : `${Math.random().toString(36).slice(2)}${Math.random().toString(36).slice(2)}`;
  return `${prefix}:${random}`;
}
