interface CryptoProvider {
  getRandomValues<T extends Uint8Array>(typedArray: T): T;
  randomUUID(): string;
}

/** What a host may already provide: Hermes ships a partial Web Crypto, Node and browsers all of it. */
interface PartialCrypto {
  getRandomValues?: Crypto["getRandomValues"];
  randomUUID?: Crypto["randomUUID"];
}

interface CryptoTarget {
  crypto?: PartialCrypto;
}

/** The Web Crypto randomness the runtime needs, served by Expo Crypto where the host lacks it. */
export class ExpoCrypto {
  constructor(private readonly provider: CryptoProvider) {}

  /** Fills every missing member of `target.crypto`, leaving what the host already provides. */
  static open(target: CryptoTarget, provider: CryptoProvider): void {
    const current = target.crypto;
    if (current?.getRandomValues && current.randomUUID) return;
    const crypto = new ExpoCrypto(provider);
    const installed = current ?? {};
    if (!current?.getRandomValues) define(installed, "getRandomValues", crypto.getRandomValues);
    if (!current?.randomUUID) define(installed, "randomUUID", crypto.randomUUID);
    if (!current) define(target, "crypto", installed);
  }

  readonly getRandomValues = <T extends ArrayBufferView>(value: T): T => {
    this.provider.getRandomValues(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
    return value;
  };

  readonly randomUUID = (): string => this.provider.randomUUID();
}

function define(target: object, property: PropertyKey, value: unknown): void {
  Object.defineProperty(target, property, { configurable: true, value, writable: true });
}
