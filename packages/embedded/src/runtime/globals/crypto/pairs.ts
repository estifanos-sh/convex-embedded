import type { NativeCrypto, NativeKey } from "../../engine";
import { Jwk } from "./jwk";
import type { Curve, Hash, Held, Pair, PairMaterial, RsaName, Shown, Usage } from "./key";
import { type Format, type KeyData, type Made, MODERN, Secrets } from "./secret";
import { Usages } from "./usages";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

const KTY: Record<Pair["family"], string> = {
  rsa: "RSA",
  ec: "EC",
  okp: "OKP",
  dsa: "AKP",
  kem: "AKP",
  hybrid: "AKP",
};
const RSA_ALGS: Record<RsaName, Record<Hash, string>> = {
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
const EC_ALGS: Record<Curve, string> = { "P-256": "ES256", "P-384": "ES384", "P-521": "ES512" };
const PRIMES = ["p", "q", "dp", "dq", "qi"] as const;

/** {@link Keyed} */
const LATTICE = {
  dsa: {
    label: "ML-DSA",
    seed: 32,
    documents: true,
    unsupported: 'ML-DSA keys do not support the "raw" format',
  },
  kem: {
    label: "ML-KEM",
    seed: 64,
    documents: true,
    unsupported: 'ML-KEM keys do not support the "raw" format',
  },
  hybrid: {
    label: "hybrid KEM",
    seed: 32,
    documents: false,
    unsupported: 'hybrid KEM keys only support the "raw-public", "raw-seed", and "jwk" formats',
  },
};

/** {@link Keyed} */
const bits = (bytes: Uint8Array): number => {
  let at = 0;
  while (at < bytes.length && bytes[at] === 0) at += 1;
  const first = bytes[at];
  return first === undefined ? 0 : (bytes.length - at - 1) * 8 + (32 - Math.clz32(first));
};

const same = (left: Uint8Array, right: Uint8Array): boolean =>
  left.length === right.length && left.every((byte, at) => byte === right[at]);

/** {@link Keyed} */
export class Pairs {
  constructor(readonly native: NativeCrypto) {}

  static operand(pair: Pair): string {
    return pair.family === "ec" ? pair.curve : pair.name;
  }

  private static roles(pair: Pair): ReturnType<typeof Usages.roles> {
    switch (pair.family) {
      case "rsa":
        return Usages.roles(pair.name === "RSA-OAEP" ? "encrypt" : "sign");
      case "ec":
        return Usages.roles(pair.name === "ECDSA" ? "sign" : "derive");
      case "okp":
        return Usages.roles(pair.name === "Ed25519" ? "sign" : "derive");
      case "dsa":
        return Usages.roles("sign");
      default:
        return Usages.roles("encapsulate");
    }
  }

  /** {@link Keyed} */
  private static lattice(
    family: keyof typeof LATTICE,
    format: Format,
  ): (typeof LATTICE)[keyof typeof LATTICE] {
    const lattice = LATTICE[family];
    if (format === "raw" || (!lattice.documents && (format === "pkcs8" || format === "spki"))) {
      throw new DOMException(lattice.unsupported, "NotSupportedError");
    }
    return lattice;
  }

  import(format: Format, data: KeyData, pair: Pair, extractable: boolean, usages: Usage[]): Made {
    const allowed = Pairs.roles(pair);
    if (pair.family === "dsa" || pair.family === "kem" || pair.family === "hybrid") {
      Pairs.lattice(pair.family, format);
    } else if (MODERN.includes(format) || (pair.family === "rsa" && format === "raw")) {
      throw new DOMException("unsupported import format", "NotSupportedError");
    }
    if (data instanceof Jwk) return this.jwk(data, pair, extractable, usages);
    const open = format === "spki" || format === "raw" || format === "raw-public";
    Usages.subset(usages, open ? allowed.public : allowed.private);
    if (pair.family === "okp" && format === "raw" && data.length !== 32) {
      throw new DOMException(`${pair.name} public key must be 256 bits`, "DataError");
    }
    const key = this.native.importKey(Pairs.operand(pair), format, data);
    return this.made(pair, key, extractable, usages);
  }

  private jwk(jwk: Jwk, pair: Pair, extractable: boolean, usages: Usage[]): Made {
    const allowed = Pairs.roles(pair);
    const lattice = pair.family === "dsa" || pair.family === "kem" || pair.family === "hybrid";
    const secret = lattice ? jwk.priv : jwk.d;
    Usages.subset(usages, secret === undefined ? allowed.public : allowed.private);
    jwk.check("kty", KTY[pair.family]);
    if (pair.family === "okp") {
      jwk.check("crv", pair.name);
      if (pair.name === "Ed25519") jwk.algorithm(["Ed25519", "EdDSA"]);
    }
    if (lattice) jwk.check("alg", pair.name);
    jwk.usable(usages, allowed.use);
    jwk.extractable(extractable);
    switch (pair.family) {
      case "rsa":
        jwk.algorithm([RSA_ALGS[pair.name][pair.hash]]);
        return this.rsa(jwk, pair, extractable, usages);
      case "ec": {
        if (jwk.crv !== pair.curve) throw new DOMException("EC curve mismatch", "DataError");
        if (pair.name === "ECDSA") jwk.algorithm([EC_ALGS[pair.curve]]);
        const key = this.native.importJwk(pair.curve, jwk.x ?? null, jwk.y ?? null, jwk.d ?? null);
        return this.made(pair, key, extractable, usages);
      }
      default: {
        const okp = pair.family === "okp";
        const member = this.decode(okp ? jwk.x : jwk.pub);
        if (member === null || (okp && member.length !== 32)) {
          throw new DOMException(okp ? "invalid key `x`" : "invalid key `pub`", "DataError");
        }
        if (secret === undefined) {
          const key = this.native.importKey(pair.name, okp ? "raw" : "raw-public", member);
          return this.made(pair, key, extractable, usages);
        }
        const seed = this.decode(secret);
        const size = pair.family === "okp" ? 32 : LATTICE[pair.family].seed;
        if (seed === null || seed.length !== size) {
          throw new DOMException(okp ? "invalid key `d`" : "invalid key `priv`", "DataError");
        }
        const derived = this.native.publicKey(pair.name, seed);
        if (!same(derived, member)) {
          throw new DOMException(
            okp ? "JWT `d` and `x` do not match" : "JWK `priv` and `pub` do not match",
            "DataError",
          );
        }
        const key = { secret: seed, public: derived, exponent: null };
        return this.made(pair, key, extractable, usages);
      }
    }
  }

  private rsa(jwk: Jwk, pair: Pair, extractable: boolean, usages: Usage[]): Made {
    const { n, e, d } = jwk;
    if (n === undefined || e === undefined)
      throw new DOMException("invalid RSA parameters", "DataError");
    if (d === undefined) {
      const key = this.native.importJwk(pair.name, n, e, null);
      return this.made(pair, key, extractable, usages);
    }
    if (jwk.oth) throw new DOMException("multi-prime RSA keys are not supported", "DataError");
    const primes = PRIMES.flatMap((member) => {
      const value = jwk[member];
      return value === undefined ? [] : [value];
    });
    if (primes.length !== 0 && primes.length !== PRIMES.length) {
      throw new DOMException("incomplete RSA private key parameters", "DataError");
    }
    const [p = null, q = null, dp = null, dq = null, qi = null] = primes;
    const key = this.native.importJwk(pair.name, n, e, d, p, q, dp, dq, qi);
    return this.made(pair, key, extractable, usages, primes.length !== 0);
  }

  private decode(text: string | undefined): Uint8Array | null {
    return text === undefined ? null : this.native.decode(text);
  }

  private made(
    pair: Pair,
    key: NativeKey,
    extractable: boolean,
    usages: Usage[],
    primes = true,
    exponent: Uint8Array | null = key.exponent,
  ): Made {
    return {
      held: {
        material: { ...pair, ...key, primes },
        type: key.secret === null ? "public" : "private",
        extractable,
        usages,
      },
      shown: Pairs.shown(pair, key, exponent),
    };
  }

  private static shown(pair: Pair, key: NativeKey, exponent: Uint8Array | null): Shown {
    switch (pair.family) {
      case "rsa":
        return {
          name: pair.name,
          modulusLength: bits(key.public),
          publicExponent: exponent?.slice(),
          hash: Secrets.hashShown(pair.hash),
        };
      case "ec":
        return { name: pair.name, namedCurve: pair.curve };
      default:
        return { name: pair.name };
    }
  }

  generate(
    pair: Pair,
    modulusLength: number | null,
    exponent: Uint8Array | null,
    extractable: boolean,
    usages: Usage[],
  ): { privateKey: Made; publicKey: Made } {
    const allowed = Pairs.roles(pair);
    Usages.subset(usages, [...allowed.private, ...allowed.public]);
    if (modulusLength !== null && (modulusLength < 512 || modulusLength > 8192)) {
      throw new DOMException("unsupported RSA modulus length", "OperationError");
    }
    const key = this.native.generate(Pairs.operand(pair), modulusLength, exponent);
    const given = exponent ?? key.exponent;
    const mine = Usages.kept(usages, allowed.private);
    const theirs = Usages.kept(usages, allowed.public);
    return {
      privateKey: this.made(pair, key, extractable, mine, true, given),
      publicKey: this.made(pair, { ...key, secret: null }, true, theirs, true, given),
    };
  }

  /** {@link Keyed} */
  private static ensureExportable(format: Format, key: PairMaterial): void {
    const half = key.secret === null ? "public" : "private";
    const wrong = (label: string): DOMException =>
      new DOMException(`invalid export format for ${label} ${half} key`, "InvalidAccessError");
    if (key.family === "rsa") {
      if (format === (key.secret === null ? "pkcs8" : "spki")) throw wrong("RSA");
      if (format === "raw" || MODERN.includes(format))
        throw new DOMException("invalid export format for RSA", "NotSupportedError");
    } else if (key.family === "ec" || key.family === "okp") {
      if (MODERN.includes(format)) {
        throw new DOMException("unsupported export format", "NotSupportedError");
      }
      if (key.secret === null ? format === "pkcs8" : format === "spki" || format === "raw") {
        throw wrong(key.family === "ec" ? "EC" : key.name);
      }
    } else {
      const { label } = Pairs.lattice(key.family, format);
      if (
        key.secret === null
          ? format === "raw-seed" || format === "pkcs8"
          : format === "raw-public" || format === "spki"
      ) {
        throw wrong(label);
      }
    }
  }

  private static head(key: PairMaterial): Record<string, string> {
    const kty = KTY[key.family];
    switch (key.family) {
      case "rsa":
        return { kty, alg: RSA_ALGS[key.name][key.hash] };
      case "ec":
        return { kty, crv: key.curve };
      case "okp":
        return key.name === "Ed25519"
          ? { kty, alg: "Ed25519", crv: key.name }
          : { kty, crv: key.name };
      default:
        return { kty, alg: key.name };
    }
  }

  export(format: Format, key: PairMaterial, held: Held): ArrayBuffer | Record<string, unknown> {
    Pairs.ensureExportable(format, key);
    const operand = Pairs.operand(key);
    if (format === "jwk") {
      const members = this.native.members(operand, key.secret, key.public, key.exponent);
      if (!key.primes) for (const prime of PRIMES) Reflect.deleteProperty(members, prime);
      return Jwk.export(held.usages, held.extractable, { ...Pairs.head(key), ...members });
    }
    if (format === "pkcs8" || format === "spki") {
      return this.native.exportKey(operand, format, key.secret, key.public, key.exponent);
    }
    return (key.secret ?? key.public).slice().buffer;
  }
}
