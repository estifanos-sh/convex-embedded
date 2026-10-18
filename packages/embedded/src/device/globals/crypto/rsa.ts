import type { NativeCrypto, NativeRsaKey } from "../../engine";
import { Jwk } from "./jwk";
import { type Hash, type Held, type Material, type RsaName, type Shown, type Usage } from "./key";
import { type Format, type KeyData, type Made, Secrets } from "./secret";
import { Usages } from "./usages";

const JWK_ALGS: Record<RsaName, Record<Hash, string>> = {
  "RSASSA-PKCS1-v1_5": {
    "SHA-1": "RS1",
    "SHA-256": "RS256",
    "SHA-384": "RS384",
    "SHA-512": "RS512",
  },
  "RSA-PSS": { "SHA-1": "PS1", "SHA-256": "PS256", "SHA-384": "PS384", "SHA-512": "PS512" },
  "RSA-OAEP": {
    "SHA-1": "RSA-OAEP",
    "SHA-256": "RSA-OAEP-256",
    "SHA-384": "RSA-OAEP-384",
    "SHA-512": "RSA-OAEP-512",
  },
};
const PRIMES = ["p", "q", "dp", "dq", "qi"] as const;
const I32_MAX = 2 ** 31 - 1;

/** The usages a private and a public key of `name` may have, and a JWK's `use`. */
const roles = (name: RsaName): { private: Usage[]; public: Usage[]; use: string } =>
  name === "RSA-OAEP"
    ? { private: ["decrypt", "unwrapKey"], public: ["encrypt", "wrapKey"], use: "enc" }
    : { private: ["sign"], public: ["verify"], use: "sig" };

/** The bits of an unsigned big-endian integer. */
const bits = (bytes: Uint8Array): number => {
  let at = 0;
  while (at < bytes.length && bytes[at] === 0) at += 1;
  const first = bytes[at];
  return first === undefined ? 0 : (bytes.length - at - 1) * 8 + (32 - Math.clz32(first));
};

/** RSASSA-PKCS1-v1_5, RSA-PSS and RSA-OAEP keys, as Convex's `rsa.rs` defines them. */
export class Rsa {
  constructor(readonly native: NativeCrypto) {}

  import(
    format: Format,
    data: KeyData,
    name: RsaName,
    hash: Hash,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    const allowed = roles(name);
    if (format === "raw") throw new DOMException("unsupported import format", "NotSupportedError");
    if (data instanceof Jwk) return this.jwk(data, name, hash, extractable, usages);
    if (format === "spki") {
      Usages.subset(usages, allowed.public);
      return Rsa.made(name, hash, false, this.native.rsaSpki(data), true, extractable, usages);
    }
    Usages.subset(usages, allowed.private);
    return Rsa.made(name, hash, true, this.native.rsaPkcs8(data), true, extractable, usages);
  }

  private jwk(jwk: Jwk, name: RsaName, hash: Hash, extractable: boolean, usages: Usage[]): Made {
    const allowed = roles(name);
    const isPrivate = jwk.d !== undefined;
    Usages.subset(usages, isPrivate ? allowed.private : allowed.public);
    jwk.check("kty", "RSA");
    jwk.usable(usages, allowed.use);
    jwk.extractable(extractable);
    jwk.algorithm([JWK_ALGS[name][hash]]);
    const { n, e, d } = jwk;
    if (n === undefined || e === undefined)
      throw new DOMException("invalid RSA parameters", "DataError");
    if (d === undefined)
      return Rsa.made(name, hash, false, this.native.rsaPublic(n, e), true, extractable, usages);
    if (jwk.oth) throw new DOMException("multi-prime RSA keys are not supported", "DataError");
    const primes = PRIMES.flatMap((member) => {
      const value = jwk[member];
      return value === undefined ? [] : [value];
    });
    if (primes.length !== 0 && primes.length !== PRIMES.length) {
      throw new DOMException("incomplete RSA private key parameters", "DataError");
    }
    const [p = null, q = null, dp = null, dq = null, qi = null] = primes;
    const key = this.native.rsaJwk(n, e, d, p, q, dp, dq, qi);
    return Rsa.made(name, hash, true, key, primes.length !== 0, extractable, usages);
  }

  static made(
    name: RsaName,
    hash: Hash,
    isPrivate: boolean,
    key: NativeRsaKey,
    primes: boolean,
    extractable: boolean,
    usages: Usage[],
    exponent: Uint8Array = key.e,
  ): Made {
    const material: Material = isPrivate
      ? { kind: "rsa-private", name, hash, der: key.der, primes, n: key.n, e: key.e }
      : { kind: "rsa-public", name, hash, n: key.n, e: key.e };
    const shown: Shown = {
      name,
      modulusLength: bits(key.n),
      publicExponent: exponent.slice(),
      hash: Secrets.hashShown(hash),
    };
    return {
      held: { material, type: isPrivate ? "private" : "public", extractable, usages },
      shown,
    };
  }

  generate(
    name: RsaName,
    modulusLength: number,
    exponent: Uint8Array,
    hash: Hash,
    extractable: boolean,
    usages: Usage[],
  ): { privateKey: Made; publicKey: Made } {
    const allowed = roles(name);
    Usages.subset(usages, [...allowed.private, ...allowed.public]);
    if (modulusLength < 512 || modulusLength > 8192) {
      throw new DOMException("unsupported RSA modulus length", "OperationError");
    }
    const key = this.native.rsaGenerate(modulusLength, exponent);
    const privateKey = Rsa.made(
      name,
      hash,
      true,
      key,
      true,
      extractable,
      Usages.kept(usages, allowed.private),
      exponent,
    );
    const publicKey = Rsa.made(
      name,
      hash,
      false,
      key,
      true,
      true,
      Usages.kept(usages, allowed.public),
      exponent,
    );
    return { privateKey, publicKey };
  }

  export(format: Format, held: Held): ArrayBuffer | Record<string, unknown> {
    const material = held.material;
    if (material.kind === "rsa-private") {
      if (format === "spki") {
        throw new DOMException("invalid export format for RSA private key", "InvalidAccessError");
      }
      if (format === "raw")
        throw new DOMException("invalid export format for RSA", "NotSupportedError");
      if (format === "pkcs8")
        return this.native.rsaExport("pkcs8", material.der, material.n, material.e);
      const members = this.native.rsaMembers(material.der);
      if (!material.primes) for (const prime of PRIMES) Reflect.deleteProperty(members, prime);
      return Jwk.export(held.usages, held.extractable, {
        kty: "RSA",
        alg: JWK_ALGS[material.name][material.hash],
        ...members,
      });
    }
    if (material.kind !== "rsa-public") return {};
    if (format === "pkcs8") {
      throw new DOMException("invalid export format for RSA public key", "InvalidAccessError");
    }
    if (format === "raw")
      throw new DOMException("invalid export format for RSA", "NotSupportedError");
    if (format === "spki")
      return this.native.rsaExport("spki", new Uint8Array(), material.n, material.e);
    return Jwk.export(held.usages, held.extractable, {
      kty: "RSA",
      alg: JWK_ALGS[material.name][material.hash],
      n: this.native.encode(material.n),
      e: this.native.encode(material.e),
    });
  }

  /** A signature by RSASSA-PKCS1-v1_5, or by RSA-PSS (`salt` given), whose salt draws entropy. */
  sign(
    material: Material,
    name: "RSASSA-PKCS1-v1_5" | "RSA-PSS",
    salt: number,
    data: Uint8Array,
  ): ArrayBuffer {
    if (material.kind !== "rsa-private" || material.name !== name) {
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    }
    const pss = name === "RSA-PSS";
    if (pss) {
      this.native.entropy();
      Rsa.salt(salt);
    }
    return this.native.rsaSign(material.der, pss, material.hash, salt, data);
  }

  verify(
    material: Material,
    name: "RSASSA-PKCS1-v1_5" | "RSA-PSS",
    salt: number,
    signature: Uint8Array,
    data: Uint8Array,
  ): boolean {
    if (material.kind !== "rsa-public" || material.name !== name) {
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    }
    const pss = name === "RSA-PSS";
    if (pss) Rsa.salt(salt);
    return this.native.rsaVerify(material.n, material.e, pss, material.hash, salt, signature, data);
  }

  private static salt(salt: number): void {
    if (salt > I32_MAX) throw new DOMException("invalid saltLength", "OperationError");
  }

  encrypt(material: Material, label: Uint8Array | undefined, data: Uint8Array): ArrayBuffer {
    if (material.kind !== "rsa-public")
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    this.native.entropy();
    if (material.name !== "RSA-OAEP")
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    return this.native.rsaEncrypt(material.n, material.e, material.hash, label ?? null, data);
  }

  decrypt(material: Material, label: Uint8Array | undefined, data: Uint8Array): ArrayBuffer {
    if (material.kind !== "rsa-private" || material.name !== "RSA-OAEP") {
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    }
    return this.native.rsaDecrypt(material.der, material.hash, label ?? null, data);
  }
}
