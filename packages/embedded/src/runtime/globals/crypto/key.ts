import type { NativeKey } from "../../engine";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";
export const HASHES = ["SHA-1", "SHA-256", "SHA-384", "SHA-512"] as const;
export type Hash = (typeof HASHES)[number];

/** {@link Keyed} */
export const USAGES = [
  "encrypt",
  "decrypt",
  "sign",
  "verify",
  "deriveKey",
  "deriveBits",
  "wrapKey",
  "unwrapKey",
  "encapsulateKey",
  "encapsulateBits",
  "decapsulateKey",
  "decapsulateBits",
] as const;
export type Usage = (typeof USAGES)[number];

export const CURVES = ["P-256", "P-384", "P-521"] as const;
export type Curve = (typeof CURVES)[number];

export type AesName = "AES-CTR" | "AES-CBC" | "AES-GCM";
export type RsaName = "RSASSA-PKCS1-v1_5" | "RSA-PSS" | "RSA-OAEP";
export type EcName = "ECDSA" | "ECDH";
export type OkpCurve = "Ed25519" | "X25519";

/** {@link Keyed} */
export type LatticeName =
  | "ML-DSA-44"
  | "ML-DSA-65"
  | "ML-DSA-87"
  | "ML-KEM-512"
  | "ML-KEM-768"
  | "ML-KEM-1024"
  | "MLKEM768-P256"
  | "MLKEM768-X25519"
  | "MLKEM1024-P384";

/** {@link Keyed} */
export type Named =
  | { family: "hash"; name: Hash }
  | { family: "hmac"; name: "HMAC" }
  | { family: "aes"; name: AesName }
  | { family: "aes-kw"; name: "AES-KW" }
  | { family: "derivation"; name: "PBKDF2" | "HKDF" }
  | { family: "rsa"; name: RsaName }
  | { family: "ec"; name: EcName }
  | { family: "okp"; name: OkpCurve }
  | { family: "dsa" | "kem" | "hybrid"; name: LatticeName };

/** {@link Keyed} */
export type Pair =
  | { family: "rsa"; name: RsaName; hash: Hash }
  | { family: "ec"; name: EcName; curve: Curve }
  | { family: "okp"; name: OkpCurve }
  | { family: "dsa" | "kem" | "hybrid"; name: LatticeName };

/** {@link Keyed} */
export type PairMaterial = Pair & NativeKey & { primes: boolean };

/** {@link Keyed} */
export type SecretMaterial =
  | { family: "hmac"; name: "HMAC"; hash: Hash; length: number; secret: Uint8Array }
  | { family: "aes"; name: AesName; length: number; secret: Uint8Array }
  | { family: "derivation"; name: "PBKDF2" | "HKDF"; secret: Uint8Array };

/** {@link Keyed} */
export type Material = SecretMaterial | PairMaterial;

export type KeyType = "secret" | "private" | "public";

/** {@link Keyed} */
export interface Held {
  readonly material: Material;
  readonly type: KeyType;
  readonly extractable: boolean;
  readonly usages: readonly Usage[];
}

/** {@link Keyed} */
export type Shown = Record<string, unknown>;

/** {@link Keyed} */
export class Keyring {
  readonly type: () => never;
  readonly #mint: (held: Held) => object;
  readonly #read: (value: unknown) => Held | undefined;

  constructor() {
    let mint = (_held: Held): object => ({});
    let read = (_value: unknown): Held | undefined => undefined;

    // docs/spec/runtime/shim.yaml, Keyed
    class Key {
      readonly #held: Held;

      constructor(held: Held) {
        this.#held = held;
      }

      static {
        mint = (held: Held): object => new Key(held);
        read = (value: unknown): Held | undefined =>
          typeof value === "object" && value !== null && #held in value ? value.#held : undefined;
      }
    }
    // docs/spec/runtime/shim.yaml, Keyed; docs/spec/runtime/shim.yaml, Uncaught
    function CryptoKey(): never {
      throw new TypeError("Illegal constructor");
    }
    Object.defineProperty(CryptoKey, "prototype", { value: Key.prototype, writable: false });
    Object.defineProperty(Key.prototype, "constructor", {
      value: CryptoKey,
      enumerable: false,
      writable: true,
      configurable: true,
    });
    Object.defineProperty(Key.prototype, Symbol.toStringTag, {
      value: "CryptoKey",
      enumerable: false,
      writable: false,
      configurable: true,
    });
    this.type = CryptoKey;
    this.#mint = mint;
    this.#read = read;
  }

  /** {@link Keyed} */
  mint(held: Held, algorithm: Shown): object {
    const key = this.#mint(held);
    const define = (name: string, value: unknown): void => {
      Object.defineProperty(key, name, {
        value,
        writable: false,
        enumerable: true,
        configurable: false,
      });
    };
    define("type", held.type);
    define("extractable", held.extractable);
    define("algorithm", Keyring.record(algorithm));
    define("usages", [...held.usages]);
    return key;
  }

  /** {@link Keyed} */
  static record(fields: Shown): Shown {
    const out = { ...fields };
    Reflect.setPrototypeOf(out, null);
    return out;
  }

  /** {@link Keyed} */
  read(value: unknown): Held {
    const held = this.#read(value);
    if (held === undefined) throw new TypeError("not of type CryptoKey");
    return held;
  }
}
