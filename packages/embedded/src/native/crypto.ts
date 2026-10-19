interface PartialCrypto {
  getRandomValues?: Crypto["getRandomValues"];
  randomUUID?: Crypto["randomUUID"];
}

interface CryptoTarget {
  crypto?: PartialCrypto;
}

/** The Web Crypto randomness the runtime needs, which Hermes lacks and the native module serves. */
export class MobileCrypto {
  constructor(private readonly fill: (bytes: Uint8Array) => void) {}

  /** Fills every missing member of `target.crypto`, leaving what the host already provides. */
  static open(target: CryptoTarget, fill: (bytes: Uint8Array) => void): void {
    const current = target.crypto;
    if (current?.getRandomValues && current.randomUUID) return;
    const crypto = new MobileCrypto(fill);
    const installed = current ?? {};
    if (!current?.getRandomValues) define(installed, "getRandomValues", crypto.getRandomValues);
    if (!current?.randomUUID) define(installed, "randomUUID", crypto.randomUUID);
    if (!current) define(target, "crypto", installed);
  }

  readonly getRandomValues = <T extends ArrayBufferView>(value: T): T => {
    this.fill(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
    return value;
  };

  readonly randomUUID = (): `${string}-${string}-${string}-${string}-${string}` => {
    const bytes = new Uint8Array(16);
    this.fill(bytes);
    bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x40;
    bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
    const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
    return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
  };
}

function define(target: object, property: PropertyKey, value: unknown): void {
  Object.defineProperty(target, property, { configurable: true, value, writable: true });
}
