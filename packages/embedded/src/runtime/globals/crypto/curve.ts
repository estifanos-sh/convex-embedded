import type { NativeCrypto, NativeEcKey } from "../../engine";
import { Jwk } from "./jwk";
import { type Curve, type EcName, type Hash, type Held, type Material, type Usage } from "./key";
import { type Format, type KeyData, type Made, MODERN } from "./secret";
import { Usages } from "./usages";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

const JWK_ALGS: Record<Curve, string> = { "P-256": "ES256", "P-384": "ES384", "P-521": "ES512" };
const SIZES: Record<Curve, number> = { "P-256": 32, "P-384": 48, "P-521": 66 };

/** {@link Keyed} */
const roles = (name: EcName): { private: Usage[]; public: Usage[]; use: string } =>
  name === "ECDSA"
    ? { private: ["sign"], public: ["verify"], use: "sig" }
    : { private: ["deriveKey", "deriveBits"], public: [], use: "enc" };

/** {@link Keyed} */
export class Curves {
  constructor(readonly native: NativeCrypto) {}

  import(
    format: Format,
    data: KeyData,
    name: EcName,
    curve: Curve,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    const allowed = roles(name);
    if (MODERN.includes(format)) {
      throw new DOMException("unsupported import format", "NotSupportedError");
    }
    if (data instanceof Jwk) return this.jwk(data, name, curve, extractable, usages);
    if (format === "pkcs8") {
      Usages.subset(usages, allowed.private);
      return Curves.made(name, curve, this.native.ecPkcs8(curve, data), extractable, usages);
    }
    Usages.subset(usages, allowed.public);
    const point =
      format === "spki" ? this.native.ecSpki(curve, data) : this.native.ecPoint(curve, data);
    return Curves.made(name, curve, { d: null, point }, extractable, usages);
  }

  private jwk(jwk: Jwk, name: EcName, curve: Curve, extractable: boolean, usages: Usage[]): Made {
    const allowed = roles(name);
    Usages.subset(usages, jwk.d === undefined ? allowed.public : allowed.private);
    jwk.check("kty", "EC");
    jwk.usable(usages, allowed.use);
    jwk.extractable(extractable);
    if (jwk.crv !== curve) {
      throw new DOMException("EC curve mismatch", "DataError");
    }
    if (name === "ECDSA") jwk.algorithm([JWK_ALGS[curve]]);
    const key = this.native.ecJwk(curve, jwk.x ?? null, jwk.y ?? null, jwk.d ?? null);
    return Curves.made(name, curve, key, extractable, usages);
  }

  static made(
    name: EcName,
    curve: Curve,
    key: NativeEcKey,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    const material: Material =
      key.d === null
        ? { kind: "ec-public", name, curve, point: key.point }
        : { kind: "ec-private", name, curve, d: key.d, point: key.point };
    return {
      held: { material, type: key.d === null ? "public" : "private", extractable, usages },
      shown: { name, namedCurve: curve },
    };
  }

  generate(
    name: EcName,
    curve: Curve,
    extractable: boolean,
    usages: Usage[],
  ): { privateKey: Made; publicKey: Made } {
    const allowed = roles(name);
    Usages.subset(usages, [...allowed.private, ...allowed.public]);
    const key = this.native.ecGenerate(curve);
    const mine = name === "ECDSA" ? Usages.kept(usages, allowed.private) : usages;
    return {
      privateKey: Curves.made(name, curve, key, extractable, mine),
      publicKey: Curves.made(
        name,
        curve,
        { d: null, point: key.point },
        true,
        Usages.kept(usages, allowed.public),
      ),
    };
  }

  export(format: Format, held: Held): ArrayBuffer | Record<string, unknown> {
    const material = held.material;
    if (material.kind === "ec-private") {
      if (MODERN.includes(format)) {
        throw new DOMException("unsupported export format", "NotSupportedError");
      }
      if (format === "spki" || format === "raw") {
        throw new DOMException("invalid export format for EC private key", "InvalidAccessError");
      }
      if (format === "pkcs8")
        return this.native.ecExport(material.curve, "pkcs8", material.d, material.point);
      return Jwk.export(held.usages, held.extractable, {
        kty: "EC",
        crv: material.curve,
        ...this.native.ecMembers(material.curve, material.d, material.point),
      });
    }
    if (material.kind !== "ec-public") return {};
    if (MODERN.includes(format)) {
      throw new DOMException("unsupported export format", "NotSupportedError");
    }
    if (format === "pkcs8") {
      throw new DOMException("invalid export format for EC public key", "InvalidAccessError");
    }
    if (format === "raw") return material.point.slice().buffer;
    if (format === "spki")
      return this.native.ecExport(material.curve, "spki", null, material.point);
    return Jwk.export(held.usages, held.extractable, {
      kty: "EC",
      crv: material.curve,
      ...this.native.ecMembers(material.curve, null, material.point),
    });
  }

  /** {@link Keyed} */
  sign(material: Material, hash: Hash, data: Uint8Array): ArrayBuffer {
    if (material.kind !== "ec-private")
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    this.native.entropy();
    if (material.name !== "ECDSA")
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    return this.native.ecSign(material.curve, hash, material.d, data);
  }

  verify(material: Material, hash: Hash, signature: Uint8Array, data: Uint8Array): boolean {
    if (material.kind !== "ec-public" || material.name !== "ECDSA") {
      throw new DOMException("invalid algorithm for key", "InvalidAccessError");
    }
    if (signature.length !== SIZES[material.curve] * 2) return false;
    return this.native.ecVerify(material.curve, hash, material.point, signature, data);
  }

  /** {@link Keyed} */
  derive(base: Material, peer: Material): Uint8Array {
    if (base.kind !== "ec-private") {
      throw new DOMException("Base key must be an EC private key", "InvalidAccessError");
    }
    if (base.name !== "ECDH")
      throw new DOMException("Base key algorithm must be ECDH", "InvalidAccessError");
    if (peer.kind !== "ec-public") {
      throw new DOMException("Public key must be an EC public key", "InvalidAccessError");
    }
    if (peer.name !== "ECDH")
      throw new DOMException("Public key algorithm must be ECDH", "InvalidAccessError");
    if (peer.curve !== base.curve) {
      throw new DOMException(
        "Private and public keys must use the same curve",
        "InvalidAccessError",
      );
    }
    return new Uint8Array(this.native.ecDerive(base.curve, base.d, peer.point));
  }
}
