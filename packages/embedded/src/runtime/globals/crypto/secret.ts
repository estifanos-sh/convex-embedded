import type { NativeCrypto } from "../../engine";
import { Jwk } from "./jwk";
import {
  type AesName,
  type Hash,
  type Held,
  Keyring,
  type Material,
  type SecretMaterial,
  type Shown,
  type Usage,
} from "./key";
import { Usages } from "./usages";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

export type Format = "raw" | "pkcs8" | "spki" | "jwk" | "raw-public" | "raw-seed";

/** {@link Keyed} */
export const MODERN: readonly Format[] = ["raw-public", "raw-seed"];

/** {@link Keyed} */
export type KeyData = Uint8Array | Jwk;

/** {@link Keyed} */
export interface Made {
  held: Held;
  shown: Shown;
}

const BLOCK_BITS: Record<Hash, number> = {
  "SHA-1": 512,
  "SHA-256": 512,
  "SHA-384": 1024,
  "SHA-512": 1024,
};
const HMAC_ALGS: Record<Hash, string> = {
  "SHA-1": "HS1",
  "SHA-256": "HS256",
  "SHA-384": "HS384",
  "SHA-512": "HS512",
};
const AES_SUFFIX: Record<AesName, string> = {
  "AES-CTR": "CTR",
  "AES-CBC": "CBC",
  "AES-GCM": "GCM",
};
const AES_USAGES: readonly Usage[] = ["encrypt", "decrypt", "wrapKey", "unwrapKey"];
const DERIVE_USAGES: readonly Usage[] = ["deriveKey", "deriveBits"];
const AES_LENGTHS = [128, 192, 256];
/** {@link Keyed} */
const DERIVE_BITS_MAX = 8 * 65536;
const GCM_TAGS = [32, 64, 96, 104, 112, 120, 128];

/** {@link Keyed} */
export type LengthSite = "import" | "generate" | "derive";

/** {@link Keyed} */
export class Secrets {
  constructor(readonly native: NativeCrypto) {}

  static hashShown(hash: Hash): Shown {
    return Keyring.record({ name: hash });
  }

  /** {@link Keyed} */
  static hmacLength(hash: Hash, length: number | undefined, site: LengthSite): number {
    if (length === undefined) return BLOCK_BITS[hash];
    if (length === 0) {
      const name = site === "import" ? "DataError" : site === "generate" ? "OperationError" : "";
      if (name === "") throw new TypeError("length must not be zero");
      throw new DOMException("length must not be zero", name);
    }
    if (length % 8 !== 0) throw new TypeError("length must be a multiple of 8");
    return length;
  }

  /** {@link Keyed} */
  static aesLength(length: number): number {
    if (!AES_LENGTHS.includes(length)) {
      throw new DOMException("AES key length must be 128, 192, or 256 bits", "OperationError");
    }
    return length;
  }

  private secret(data: KeyData, jwk: (key: Jwk) => Uint8Array): Uint8Array {
    return data instanceof Jwk ? jwk(data) : data;
  }

  private bytes(text: string | undefined): Uint8Array | null {
    return text === undefined ? null : this.native.decode(text);
  }

  importHmac(
    format: Format,
    data: KeyData,
    hash: Hash,
    length: number | undefined,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    Usages.subset(usages, ["sign", "verify"]);
    if (format === "pkcs8" || format === "spki" || MODERN.includes(format)) {
      throw new DOMException("unsupported import format", "NotSupportedError");
    }
    const secret = this.secret(data, (jwk) => {
      jwk.check("kty", "oct");
      const bytes = this.bytes(jwk.k);
      if (bytes === null) throw new DOMException("invalid key data", "DataError");
      jwk.algorithm([HMAC_ALGS[hash]]);
      jwk.usable(usages, "sig");
      jwk.extractable(extractable);
      return bytes;
    });
    let bits = secret.length * 8;
    if (bits === 0) throw new DOMException("provided HMAC key is empty", "DataError");
    if (length !== undefined) {
      const requested = Secrets.hmacLength(hash, length, "import");
      if (requested > bits) {
        throw new DOMException("provided HMAC key is shorter than requested length", "DataError");
      }
      if (requested <= bits - 8) {
        throw new DOMException("provided HMAC key is longer than requested length", "DataError");
      }
      bits = requested;
    }
    const material = { family: "hmac", name: "HMAC", hash, length: bits, secret } as const;
    return this.made(material, extractable, usages);
  }

  generateHmac(
    hash: Hash,
    length: number | undefined,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    Usages.subset(usages, ["sign", "verify"]);
    const bits = Secrets.hmacLength(hash, length, "generate");
    const secret = this.native.random(Math.ceil(bits / 8));
    const material = { family: "hmac", name: "HMAC", hash, length: bits, secret } as const;
    return this.made(material, extractable, usages);
  }

  importAes(
    format: Format,
    data: KeyData,
    name: AesName,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    Usages.subset(usages, AES_USAGES);
    if (format === "pkcs8" || format === "spki" || MODERN.includes(format)) {
      throw new DOMException("unsupported import format", "NotSupportedError");
    }
    const secret = this.secret(data, (jwk) => {
      jwk.check("kty", "oct");
      const bytes = this.bytes(jwk.k);
      if (bytes === null) throw new DOMException("invalid key data", "DataError");
      Secrets.aesBits(bytes);
      jwk.algorithm([`A${bytes.length * 8}${AES_SUFFIX[name]}`]);
      jwk.usable(usages, "enc");
      jwk.extractable(extractable);
      return bytes;
    });
    const length = Secrets.aesBits(secret);
    return this.made({ family: "aes", name, length, secret }, extractable, usages);
  }

  private static aesBits(secret: Uint8Array): number {
    const bits = secret.length * 8;
    if (!AES_LENGTHS.includes(bits)) throw new DOMException("invalid key length", "DataError");
    return bits;
  }

  generateAes(name: AesName, length: number, extractable: boolean, usages: Usage[]): Made {
    Usages.subset(usages, AES_USAGES);
    const bits = Secrets.aesLength(length);
    const secret = this.native.random(bits / 8);
    return this.made({ family: "aes", name, length: bits, secret }, extractable, usages);
  }

  importDerivation(
    name: "PBKDF2" | "HKDF",
    format: Format,
    data: KeyData,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    if (format !== "raw" || data instanceof Jwk) {
      throw new DOMException("unsupported input format", "NotSupportedError");
    }
    Usages.subset(usages, DERIVE_USAGES);
    if (extractable) {
      throw new DOMException(`${name} keys cannot be extractable`, "SyntaxError");
    }
    return this.made({ family: "derivation", name, secret: data }, extractable, usages);
  }

  private made(material: SecretMaterial, extractable: boolean, usages: Usage[]): Made {
    return {
      held: { material, type: "secret", extractable, usages },
      shown: Secrets.shown(material),
    };
  }

  private static shown(material: SecretMaterial): Shown {
    switch (material.family) {
      case "hmac": {
        const hash = Secrets.hashShown(material.hash);
        return { name: material.name, hash, length: material.length };
      }
      case "aes":
        return { name: material.name, length: material.length };
      default:
        return { name: material.name };
    }
  }

  /** {@link Keyed} */
  export(
    format: Format,
    material: Extract<SecretMaterial, { family: "hmac" | "aes" }>,
    held: Held,
  ): ArrayBuffer | Record<string, unknown> {
    if (format === "pkcs8" || format === "spki" || MODERN.includes(format)) {
      throw new DOMException("unsupported export format", "NotSupportedError");
    }
    if (format === "raw") return material.secret.slice().buffer;
    const alg =
      material.family === "hmac"
        ? HMAC_ALGS[material.hash]
        : `A${material.length}${AES_SUFFIX[material.name]}`;
    return Jwk.export(held.usages, held.extractable, {
      kty: "oct",
      alg,
      k: this.native.encode(material.secret),
    });
  }

  aesCtr(secret: Uint8Array, counter: Uint8Array, length: number, data: Uint8Array): ArrayBuffer {
    if (counter.length !== 16) throw new DOMException("counter must be 16 bytes", "OperationError");
    if (length === 0 || length > 128)
      throw new DOMException("invalid counter length", "OperationError");
    // docs/spec/runtime/shim.yaml, Keyed
    const limit = length + 4 >= 64 ? 0 : 2 ** (length + 4);
    if (length < 64 && data.length > limit) {
      throw new DOMException("too much data for counter length", "OperationError");
    }
    return this.native.ctr(secret, counter, length, data);
  }

  aesCbc(encrypt: boolean, secret: Uint8Array, iv: Uint8Array, data: Uint8Array): ArrayBuffer {
    if (iv.length !== 16) throw new DOMException("iv must be 16 bytes", "OperationError");
    return this.native.cbc(encrypt, secret, iv, data);
  }

  aesGcm(
    encrypt: boolean,
    secret: Uint8Array,
    iv: Uint8Array,
    additional: Uint8Array | undefined,
    tagLength: number | undefined,
    data: Uint8Array,
  ): ArrayBuffer {
    const tag = tagLength ?? 128;
    if (!GCM_TAGS.includes(tag)) {
      throw new DOMException(
        `tagLength must be one of [${GCM_TAGS.join(", ")}] bits`,
        "OperationError",
      );
    }
    if (iv.length === 0) throw new DOMException("invalid AES-GCM IV length", "OperationError");
    if (!encrypt && data.length < tag / 8) {
      throw new DOMException("The provided data is too small.", "OperationError");
    }
    return this.native.gcm(encrypt, secret, iv, additional ?? new Uint8Array(), tag / 8, data);
  }

  pbkdf2(
    material: Material,
    hash: Hash,
    iterations: number,
    salt: Uint8Array,
    length: number | undefined,
  ): Uint8Array {
    if (iterations === 0) throw new DOMException("iterations cannot be zero", "OperationError");
    const bits = Secrets.derivedLength(length);
    if (bits > DERIVE_BITS_MAX) {
      throw new DOMException(`cannot generate more than ${DERIVE_BITS_MAX} bits`, "OperationError");
    }
    if (material.name !== "PBKDF2") return new Uint8Array();
    return new Uint8Array(this.native.pbkdf2(hash, material.secret, salt, iterations, bits / 8));
  }

  hkdf(
    material: Material,
    hash: Hash,
    salt: Uint8Array,
    info: Uint8Array,
    length: number | undefined,
  ): Uint8Array {
    const bits = Secrets.derivedLength(length);
    if (material.name !== "HKDF") return new Uint8Array();
    return new Uint8Array(this.native.hkdf(hash, material.secret, salt, info, bits / 8));
  }

  /** {@link Keyed} */
  private static derivedLength(length: number | undefined): number {
    if (length === undefined) throw new DOMException("length cannot be null", "OperationError");
    if (length % 8 !== 0)
      throw new DOMException("length must be a multiple of 8", "OperationError");
    return length;
  }
}
