import { EmbeddedInvalidArgumentError } from "../lib/error";

interface CryptoProvider {
  digest(algorithm: "SHA-256", data: BufferSource): Promise<ArrayBuffer>;
  getRandomValues<T extends Uint8Array>(typedArray: T): T;
  randomUUID(): string;
}

/** What a host may already provide: Hermes ships a partial Web Crypto, Node and browsers all of it. */
interface PartialCrypto {
  getRandomValues?: Crypto["getRandomValues"];
  randomUUID?: Crypto["randomUUID"];
  subtle?: { digest?: SubtleCrypto["digest"] };
}

interface CryptoTarget {
  crypto?: PartialCrypto;
}

/** The Web Crypto subset the runtime needs, served by Expo Crypto where the host lacks it. */
export class ExpoCrypto {
  readonly subtle: { digest: SubtleCrypto["digest"] };

  constructor(private readonly provider: CryptoProvider) {
    this.subtle = { digest: (algorithm, data) => this.digest(algorithm, data) };
  }

  /** Fills every missing member of `target.crypto`, leaving what the host already provides. */
  static open(target: CryptoTarget, provider: CryptoProvider): void {
    const current = target.crypto;
    if (current?.getRandomValues && current.randomUUID && current.subtle?.digest) return;
    const crypto = new ExpoCrypto(provider);
    const installed = current ?? {};
    if (!current?.getRandomValues) define(installed, "getRandomValues", crypto.getRandomValues);
    if (!current?.randomUUID) define(installed, "randomUUID", crypto.randomUUID);
    if (!current?.subtle) {
      define(installed, "subtle", crypto.subtle);
    } else if (!current.subtle.digest) {
      define(current.subtle, "digest", crypto.subtle.digest);
    }
    if (!current) define(target, "crypto", installed);
  }

  readonly getRandomValues = <T extends ArrayBufferView>(value: T): T => {
    this.provider.getRandomValues(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
    return value;
  };

  readonly randomUUID = (): string => this.provider.randomUUID();

  private digest(algorithm: AlgorithmIdentifier, data: BufferSource): Promise<ArrayBuffer> {
    const name = typeof algorithm === "string" ? algorithm : algorithm.name;
    if (name.toUpperCase().replaceAll("-", "") !== "SHA256") {
      return Promise.reject(
        new EmbeddedInvalidArgumentError(`Unsupported Expo crypto digest algorithm: ${name}`),
      );
    }
    return this.provider.digest("SHA-256", data);
  }
}

function define(target: object, property: PropertyKey, value: unknown): void {
  Object.defineProperty(target, property, { configurable: true, value, writable: true });
}
