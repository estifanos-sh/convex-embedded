export function arrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.slice().buffer;
}

export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, at) => byte === b[at]);
}

export function u64(value: number | bigint): Uint8Array {
  const wide = BigInt.asUintN(64, BigInt(value));
  const out = new Uint8Array(8);
  let high = Number(wide >> 32n);
  let low = Number(wide & 0xffffffffn);
  for (let at = 7; at >= 4; at -= 1, low >>>= 8) out[at] = low & 0xff;
  for (let at = 3; at >= 0; at -= 1, high >>>= 8) out[at] = high & 0xff;
  return out;
}
