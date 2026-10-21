import type { NativeCrypto } from "../../engine";
import { Jwk } from "./jwk";
import {
  type AesName,
  type Hash,
  type Held,
  Keyring,
  type Material,
  type Shown,
  type Usage,
} from "./key";
import { Usages } from "./usages";

export type Format = "raw" | "pkcs8" | "spki" | "jwk";

/** Key data as `importKey` reads it: bytes, or a JWK. */
export type KeyData = Uint8Array | Jwk;

/** A key's held state and the algorithm it shows. */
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
/** Convex's `DERIVE_BITS_MAX`: 64 KiB, in bits. */
const DERIVE_BITS_MAX = 8 * 65536;
const GCM_TAGS = [32, 64, 96, 104, 112, 120, 128];

/** Where a length that must not be zero comes from, which decides the error Convex throws. */
export type LengthSite = "import" | "generate" | "derive";

/**
 * HMAC, AES-CBC, AES-CTR, AES-GCM, PBKDF2 and HKDF keys and what they compute, as Convex's
 * `hmac.rs`, `aes.rs`, `pbkdf2.rs` and `hkdf.rs` define them; the arithmetic is `__native.crypto`'s.
 */
export class Secrets {
  constructor(readonly native: NativeCrypto) {}

  static hashShown(hash: Hash): Shown {
    return Keyring.record({ name: hash });
  }

  /** Convex's `HmacImportParams::get_key_length`, its zero refused as `site` refuses it. */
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

  /** Convex's `AesKeyGenParams::get_key_length`. */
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
    if (format === "pkcs8" || format === "spki") {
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
    return this.made({ kind: "hmac", hash, length: bits, secret }, extractable, usages);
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
    return this.made({ kind: "hmac", hash, length: bits, secret }, extractable, usages);
  }

  importAes(
    format: Format,
    data: KeyData,
    name: AesName,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    Usages.subset(usages, AES_USAGES);
    if (format === "pkcs8" || format === "spki") {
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
    return this.made({ kind: "aes", name, length, secret }, extractable, usages);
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
    return this.made({ kind: "aes", name, length: bits, secret }, extractable, usages);
  }

  importDerivation(
    kind: "pbkdf2" | "hkdf",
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
      throw new DOMException(
        `${kind === "pbkdf2" ? "PBKDF2" : "HKDF"} keys cannot be extractable`,
        "SyntaxError",
      );
    }
    return this.made({ kind, secret: data }, extractable, usages);
  }

  private made(material: Material, extractable: boolean, usages: Usage[]): Made {
    return {
      held: { material, type: "secret", extractable, usages },
      shown: Secrets.shown(material),
    };
  }

  static shown(material: Material): Shown {
    switch (material.kind) {
      case "hmac":
        return { name: "HMAC", hash: Secrets.hashShown(material.hash), length: material.length };
      case "aes":
        return { name: material.name, length: material.length };
      case "pbkdf2":
        return { name: "PBKDF2" };
      case "hkdf":
        return { name: "HKDF" };
      default:
        return {};
    }
  }

  /** A secret key's export: its bytes raw, or its JWK. */
  export(format: Format, held: Held): ArrayBuffer | Record<string, unknown> {
    const material = held.material;
    if (material.kind !== "hmac" && material.kind !== "aes") return {};
    if (format === "pkcs8" || format === "spki") {
      throw new DOMException("unsupported export format", "NotSupportedError");
    }
    if (format === "raw") return material.secret.slice().buffer;
    const alg =
      material.kind === "hmac"
        ? HMAC_ALGS[material.hash]
        : `A${material.length}${AES_SUFFIX[material.name]}`;
    return Jwk.export(held.usages, held.extractable, {
      kty: "oct",
      alg,
      k: this.native.encode(material.secret),
    });
  }

  aesCtr(material: Material, counter: Uint8Array, length: number, data: Uint8Array): ArrayBuffer {
    if (material.kind !== "aes" || material.name !== "AES-CTR") {
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    }
    if (counter.length !== 16) throw new DOMException("counter must be 16 bytes", "OperationError");
    if (length === 0 || length > 128)
      throw new DOMException("invalid counter length", "OperationError");
    // Convex bounds the data by `16usize.checked_shl(length)`, whose high bits a shift past 60
    // drops: a 60 to 63 bit counter admits no data, and one of 64 bits or more admits any.
    const limit = length + 4 >= 64 ? 0 : 2 ** (length + 4);
    if (length < 64 && data.length > limit) {
      throw new DOMException("too much data for counter length", "OperationError");
    }
    return this.native.ctr(material.secret, counter, length, data);
  }

  aesCbc(encrypt: boolean, material: Material, iv: Uint8Array, data: Uint8Array): ArrayBuffer {
    if (material.kind !== "aes" || material.name !== "AES-CBC") {
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    }
    if (iv.length !== 16) throw new DOMException("iv must be 16 bytes", "OperationError");
    return this.native.cbc(encrypt, material.secret, iv, data);
  }

  aesGcm(
    encrypt: boolean,
    material: Material,
    iv: Uint8Array,
    additional: Uint8Array | undefined,
    tagLength: number | undefined,
    data: Uint8Array,
  ): ArrayBuffer {
    if (material.kind !== "aes" || material.name !== "AES-GCM") {
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    }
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
    return this.native.gcm(
      encrypt,
      material.secret,
      iv,
      additional ?? new Uint8Array(),
      tag / 8,
      data,
    );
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
    if (material.kind !== "pbkdf2") return new Uint8Array();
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
    if (material.kind !== "hkdf") return new Uint8Array();
    return new Uint8Array(this.native.hkdf(hash, material.secret, salt, info, bits / 8));
  }

  /** A derivation's length, which PBKDF2 and HKDF require whole bytes of. */
  private static derivedLength(length: number | undefined): number {
    if (length === undefined) throw new DOMException("length cannot be null", "OperationError");
    if (length % 8 !== 0)
      throw new DOMException("length must be a multiple of 8", "OperationError");
    return length;
  }
}
