export const HASHES = ["SHA-1", "SHA-256", "SHA-384", "SHA-512"] as const;
export type Hash = (typeof HASHES)[number];

/** Convex's `KeyUsage`, in its declared order, which its `unknown variant` errors list. */
export const USAGES = [
  "encrypt",
  "decrypt",
  "sign",
  "verify",
  "deriveKey",
  "deriveBits",
  "wrapKey",
  "unwrapKey",
] as const;
export type Usage = (typeof USAGES)[number];

export const CURVES = ["P-256", "P-384", "P-521"] as const;
export type Curve = (typeof CURVES)[number];

export type AesName = "AES-CTR" | "AES-CBC" | "AES-GCM";
export type RsaName = "RSASSA-PKCS1-v1_5" | "RSA-PSS" | "RSA-OAEP";
export type EcName = "ECDSA" | "ECDH";

/**
 * What a key computes with, which the shim alone reads: a secret's bytes, an RSA private key as
 * its PKCS #1 `RSAPrivateKey` and a public one as its modulus and exponent, an EC private key as
 * its scalar and point and a public one as its uncompressed SEC1 point, an Ed25519 or X25519
 * private key as its 32 secret bytes and its public key.
 */
export type Material =
  | { kind: "hmac"; hash: Hash; length: number; secret: Uint8Array }
  | { kind: "aes"; name: AesName; length: number; secret: Uint8Array }
  | { kind: "pbkdf2"; secret: Uint8Array }
  | { kind: "hkdf"; secret: Uint8Array }
  | {
      kind: "rsa-private";
      name: RsaName;
      hash: Hash;
      der: Uint8Array;
      primes: boolean;
      n: Uint8Array;
      e: Uint8Array;
    }
  | { kind: "rsa-public"; name: RsaName; hash: Hash; n: Uint8Array; e: Uint8Array }
  | { kind: "ec-private"; name: EcName; curve: Curve; d: Uint8Array; point: Uint8Array }
  | { kind: "ec-public"; name: EcName; curve: Curve; point: Uint8Array }
  | { kind: "ed25519-private"; secret: Uint8Array; x: Uint8Array }
  | { kind: "ed25519-public"; x: Uint8Array }
  | { kind: "x25519-private"; secret: Uint8Array; x: Uint8Array }
  | { kind: "x25519-public"; x: Uint8Array };

export type KeyType = "secret" | "private" | "public";

/** A key as Convex's op layer holds it (`crypto_key.rs` `CryptoKey`). */
export interface Held {
  readonly material: Material;
  readonly type: KeyType;
  readonly extractable: boolean;
  readonly usages: readonly Usage[];
}

/** The algorithm a key shows, as Convex's ops serialize it: a null-prototype record. */
export type Shown = Record<string, unknown>;

/**
 * `CryptoKey` (`isolate/src/udf_runtime.rs`): a class whose constructor throws, and whose
 * instances carry what they compute with where only this keyring reads it. `type`,
 * `extractable`, `algorithm` and `usages` are each a read-only, permanent own property, as
 * Convex defines them on its keys; changing the arrays and records they hold changes nothing a
 * key computes.
 */
export class Keyring {
  readonly type: () => never;
  readonly #mint: (held: Held) => object;
  readonly #read: (value: unknown) => Held | undefined;

  constructor() {
    let mint = (_held: Held): object => ({});
    let read = (_value: unknown): Held | undefined => undefined;

    // The keys' class, which nothing outside the keyring reaches: its prototype is the one
    // `CryptoKey` shows, and its constructor is `CryptoKey`'s.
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
    // Convex's `CryptoKey` is a V8 function template whose callback throws, called or constructed.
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

  /** A new key holding `held`, showing `algorithm`. */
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

  /** `fields` as a null-prototype record, the shape Convex's ops give a key's algorithm. */
  static record(fields: Shown): Shown {
    const out = { ...fields };
    Reflect.setPrototypeOf(out, null);
    return out;
  }

  /** What `value` holds when it is a key this keyring made; Convex's `not of type CryptoKey`. */
  read(value: unknown): Held {
    const held = this.#read(value);
    if (held === undefined) throw new TypeError("not of type CryptoKey");
    return held;
  }
}
