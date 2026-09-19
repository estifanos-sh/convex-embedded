export function localStorageId(): string {
  return `_storage|${hex(globalThis.crypto.getRandomValues(new Uint8Array(16)))}`;
}

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest("SHA-256", copyArrayBuffer(bytes));
  return hex(new Uint8Array(digest));
}

export function copyArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.slice().buffer;
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}
