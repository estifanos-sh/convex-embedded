const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

export function base64(bytes: Uint8Array): string {
  let out = "";
  for (let at = 0; at < bytes.length; at += 3) {
    const triple = (bytes[at]! << 16) | ((bytes[at + 1] ?? 0) << 8) | (bytes[at + 2] ?? 0);
    const width = Math.min(3, bytes.length - at);
    out += BASE64[(triple >> 18) & 0x3f]! + BASE64[(triple >> 12) & 0x3f]!;
    out += width > 1 ? BASE64[(triple >> 6) & 0x3f]! : "=";
    out += width > 2 ? BASE64[triple & 0x3f]! : "=";
  }
  return out;
}

export function unbase64(value: string): Uint8Array<ArrayBuffer> {
  if (
    value.length % 4 !== 0 ||
    !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value)
  ) {
    throw new Error("Invalid base64");
  }
  const padding = value.endsWith("==") ? 2 : value.endsWith("=") ? 1 : 0;
  const bytes = new Uint8Array((value.length / 4) * 3 - padding);
  let offset = 0;
  for (let at = 0; at < value.length; at += 4) {
    const a = BASE64.indexOf(value[at]!);
    const b = BASE64.indexOf(value[at + 1]!);
    const c = value[at + 2] === "=" ? 0 : BASE64.indexOf(value[at + 2]!);
    const d = value[at + 3] === "=" ? 0 : BASE64.indexOf(value[at + 3]!);
    const triple = (a << 18) | (b << 12) | (c << 6) | d;
    if (offset < bytes.length) bytes[offset++] = triple >> 16;
    if (offset < bytes.length) bytes[offset++] = triple >> 8;
    if (offset < bytes.length) bytes[offset++] = triple;
  }
  return bytes;
}

/** Text as URL-safe, unpadded base64. */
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
