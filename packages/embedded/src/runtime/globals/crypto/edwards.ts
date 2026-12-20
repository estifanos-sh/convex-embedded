import type { NativeCrypto, OkpCurve } from "../../engine";
import { Jwk } from "./jwk";
import type { Held, Material, Usage } from "./key";
import { type Format, type KeyData, type Made, MODERN } from "./secret";
import { Usages } from "./usages";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Keyed} */
const roles = (curve: OkpCurve): { private: Usage[]; public: Usage[]; use: string } =>
  curve === "Ed25519"
    ? { private: ["sign"], public: ["verify"], use: "sig" }
    : { private: ["deriveKey", "deriveBits"], public: [], use: "enc" };

/** {@link Keyed} */
export class Edwards {
  constructor(readonly native: NativeCrypto) {}

  import(
    format: Format,
    data: KeyData,
    curve: OkpCurve,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    const allowed = roles(curve);
    if (MODERN.includes(format)) {
      throw new DOMException("unsupported import format", "NotSupportedError");
    }
    if (data instanceof Jwk) return this.jwk(data, curve, extractable, usages);
    if (format === "pkcs8") {
      Usages.subset(usages, allowed.private);
      const secret = this.native.okpPkcs8(curve, data);
      return Edwards.made(curve, secret, this.native.okpPublic(curve, secret), extractable, usages);
    }
    Usages.subset(usages, allowed.public);
    if (format === "spki")
      return Edwards.made(curve, null, this.native.okpSpki(curve, data), extractable, usages);
    if (data.length !== 32)
      throw new DOMException(`${curve} public key must be 256 bits`, "DataError");
    return Edwards.made(curve, null, data, extractable, usages);
  }

  private jwk(jwk: Jwk, curve: OkpCurve, extractable: boolean, usages: Usage[]): Made {
    const allowed = roles(curve);
    Usages.subset(usages, jwk.d === undefined ? allowed.public : allowed.private);
    jwk.check("kty", "OKP");
    jwk.check("crv", curve);
    if (curve === "Ed25519") jwk.algorithm(["Ed25519", "EdDSA"]);
    jwk.usable(usages, allowed.use);
    jwk.extractable(extractable);
    const x = this.member(jwk.x);
    if (x === null) throw new DOMException("invalid key `x`", "DataError");
    if (jwk.d === undefined) return Edwards.made(curve, null, x, extractable, usages);
    const secret = this.member(jwk.d);
    if (secret === null) throw new DOMException("invalid key `d`", "DataError");
    const derived = this.native.okpPublic(curve, secret);
    if (!derived.every((byte, at) => byte === x[at])) {
      throw new DOMException("JWT `d` and `x` do not match", "DataError");
    }
    return Edwards.made(curve, secret, x, extractable, usages);
  }

  /** {@link Keyed} */
  private member(text: string | undefined): Uint8Array | null {
    const bytes = text === undefined ? null : this.native.decode(text);
    return bytes !== null && bytes.length === 32 ? bytes : null;
  }

  static made(
    curve: OkpCurve,
    secret: Uint8Array | null,
    x: Uint8Array,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    const material: Material =
      secret === null
        ? { kind: curve === "Ed25519" ? "ed25519-public" : "x25519-public", x }
        : { kind: curve === "Ed25519" ? "ed25519-private" : "x25519-private", secret, x };
    return {
      held: { material, type: secret === null ? "public" : "private", extractable, usages },
      shown: { name: curve },
    };
  }

  generate(
    curve: OkpCurve,
    extractable: boolean,
    usages: Usage[],
  ): { privateKey: Made; publicKey: Made } {
    const allowed = roles(curve);
    const secret = this.native.okpGenerate(curve);
    const x = this.native.okpPublic(curve, secret);
    Usages.subset(usages, [...allowed.private, ...allowed.public]);
    const mine = curve === "Ed25519" ? Usages.kept(usages, allowed.private) : usages;
    return {
      privateKey: Edwards.made(curve, secret, x, extractable, mine),
      publicKey: Edwards.made(curve, null, x, true, Usages.kept(usages, allowed.public)),
    };
  }

  export(format: Format, held: Held, curve: OkpCurve): ArrayBuffer | Record<string, unknown> {
    const material = held.material;
    const alg = curve === "Ed25519" ? "Ed25519" : undefined;
    const members = { kty: "OKP", ...(alg === undefined ? {} : { alg }), crv: curve };
    if (material.kind === "ed25519-private" || material.kind === "x25519-private") {
      if (MODERN.includes(format)) {
        throw new DOMException("unsupported export format", "NotSupportedError");
      }
      if (format === "raw" || format === "spki") {
        throw new DOMException(
          `invalid export format for ${curve} private key`,
          "InvalidAccessError",
        );
      }
      if (format === "pkcs8") return this.native.okpExport(curve, "pkcs8", material.secret);
      return Jwk.export(held.usages, held.extractable, {
        ...members,
        x: this.native.encode(material.x),
        d: this.native.encode(material.secret),
      });
    }
    if (material.kind !== "ed25519-public" && material.kind !== "x25519-public") return {};
    if (MODERN.includes(format)) {
      throw new DOMException("unsupported export format", "NotSupportedError");
    }
    if (format === "pkcs8") {
      throw new DOMException(`invalid export format for ${curve} public key`, "InvalidAccessError");
    }
    if (format === "raw") return material.x.slice().buffer;
    if (format === "spki") return this.native.okpExport(curve, "spki", material.x);
    return Jwk.export(held.usages, held.extractable, {
      ...members,
      x: this.native.encode(material.x),
    });
  }

  /** {@link Keyed} */
  derive(base: Material, peer: Material): Uint8Array {
    if (base.kind !== "x25519-private") {
      throw new DOMException("Base key must be an X25519 private key", "InvalidAccessError");
    }
    if (peer.kind !== "x25519-public") {
      throw new DOMException("Public key must be an X25519 public key", "InvalidAccessError");
    }
    return new Uint8Array(this.native.xDerive(base.secret, peer.x));
  }
}
