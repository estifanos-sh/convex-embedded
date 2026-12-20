import type { NativeCrypto, NativeEncapsulated } from "../../engine";
import { Jwk } from "./jwk";
import type { Held, LatticeName, Material, Usage } from "./key";
import type { Format, KeyData, Made } from "./secret";
import { Usages } from "./usages";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Keyed} */
interface Family {
  label: string;
  seed: number;
  private: readonly Usage[];
  public: readonly Usage[];
  use: string;
  documents: boolean;
  unsupported: string;
}

const ENCAPSULATION: readonly Usage[] = ["encapsulateKey", "encapsulateBits"];
const DECAPSULATION: readonly Usage[] = ["decapsulateKey", "decapsulateBits"];

const ML_DSA: Family = {
  label: "ML-DSA",
  seed: 32,
  private: ["sign"],
  public: ["verify"],
  use: "sig",
  documents: true,
  unsupported: 'ML-DSA keys do not support the "raw" format',
};
const ML_KEM: Family = {
  label: "ML-KEM",
  seed: 64,
  private: DECAPSULATION,
  public: ENCAPSULATION,
  use: "enc",
  documents: true,
  unsupported: 'ML-KEM keys do not support the "raw" format',
};
const HYBRID_KEM: Family = {
  label: "hybrid KEM",
  seed: 32,
  private: DECAPSULATION,
  public: ENCAPSULATION,
  use: "enc",
  documents: false,
  unsupported: 'hybrid KEM keys only support the "raw-public", "raw-seed", and "jwk" formats',
};

const FAMILIES: Record<LatticeName, Family> = {
  "ML-DSA-44": ML_DSA,
  "ML-DSA-65": ML_DSA,
  "ML-DSA-87": ML_DSA,
  "ML-KEM-512": ML_KEM,
  "ML-KEM-768": ML_KEM,
  "ML-KEM-1024": ML_KEM,
  "MLKEM768-P256": HYBRID_KEM,
  "MLKEM768-X25519": HYBRID_KEM,
  "MLKEM1024-P384": HYBRID_KEM,
};

/** {@link Keyed} */
export const SIGNERS: Record<string, LatticeName> = {
  "ml-dsa-44": "ML-DSA-44",
  "ml-dsa-65": "ML-DSA-65",
  "ml-dsa-87": "ML-DSA-87",
};

/** {@link Keyed} */
export const KEMS: Record<string, LatticeName> = {
  "ml-kem-512": "ML-KEM-512",
  "ml-kem-768": "ML-KEM-768",
  "ml-kem-1024": "ML-KEM-1024",
  "mlkem768-p256": "MLKEM768-P256",
  "mlkem768-x25519": "MLKEM768-X25519",
  "mlkem1024-p384": "MLKEM1024-P384",
};

/** {@link Keyed} */
export const LATTICES: Record<string, LatticeName> = { ...SIGNERS, ...KEMS };

const invalid = (): never => {
  throw new DOMException("invalid algorithm for key", "InvalidAccessError");
};

const same = (left: Uint8Array, right: Uint8Array): boolean =>
  left.length === right.length && left.every((byte, at) => byte === right[at]);

/** {@link Keyed} */
export class Lattices {
  constructor(readonly native: NativeCrypto) {}

  import(
    format: Format,
    data: KeyData,
    name: LatticeName,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    const family = FAMILIES[name];
    if (format === "raw" || (!family.documents && (format === "pkcs8" || format === "spki"))) {
      throw new DOMException(family.unsupported, "NotSupportedError");
    }
    if (data instanceof Jwk) return this.jwk(data, name, extractable, usages);
    if (format === "spki" || format === "raw-public") {
      Usages.subset(usages, family.public);
      const pub =
        format === "spki"
          ? this.native.latticeSpki(name, data)
          : this.native.latticeRaw(name, data);
      return Lattices.made(name, null, pub, extractable, usages);
    }
    Usages.subset(usages, family.private);
    const seed = format === "pkcs8" ? this.native.latticePkcs8(name, data) : data;
    return Lattices.made(name, seed, this.native.latticeSeed(name, seed), extractable, usages);
  }

  private jwk(jwk: Jwk, name: LatticeName, extractable: boolean, usages: Usage[]): Made {
    const family = FAMILIES[name];
    Usages.subset(usages, jwk.priv === undefined ? family.public : family.private);
    jwk.check("kty", "AKP");
    jwk.check("alg", name);
    jwk.usable(usages, family.use);
    jwk.extractable(extractable);
    const pub = jwk.pub === undefined ? null : this.native.decode(jwk.pub);
    if (pub === null) throw new DOMException("invalid key `pub`", "DataError");
    if (jwk.priv === undefined) {
      return Lattices.made(name, null, this.native.latticeRaw(name, pub), extractable, usages);
    }
    const seed = this.native.decode(jwk.priv);
    if (seed === null || seed.length !== family.seed) {
      throw new DOMException("invalid key `priv`", "DataError");
    }
    const derived = this.native.latticeSeed(name, seed);
    if (!same(derived, pub)) {
      throw new DOMException("JWK `priv` and `pub` do not match", "DataError");
    }
    return Lattices.made(name, seed, derived, extractable, usages);
  }

  static made(
    name: LatticeName,
    seed: Uint8Array | null,
    pub: Uint8Array,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    const material: Material =
      seed === null
        ? { kind: "lattice-public", name, pub }
        : { kind: "lattice-private", name, seed, pub };
    return {
      held: { material, type: seed === null ? "public" : "private", extractable, usages },
      shown: { name },
    };
  }

  generate(
    name: LatticeName,
    extractable: boolean,
    usages: Usage[],
  ): { privateKey: Made; publicKey: Made } {
    const family = FAMILIES[name];
    Usages.subset(usages, [...family.public, ...family.private]);
    const seed = this.native.random(family.seed);
    const pub = this.native.latticeSeed(name, seed);
    return {
      privateKey: Lattices.made(name, seed, pub, extractable, Usages.kept(usages, family.private)),
      publicKey: Lattices.made(name, null, pub, true, Usages.kept(usages, family.public)),
    };
  }

  export(format: Format, held: Held): ArrayBuffer | Record<string, unknown> {
    const material = held.material;
    if (material.kind !== "lattice-private" && material.kind !== "lattice-public") return {};
    const family = FAMILIES[material.name];
    const members = { kty: "AKP", alg: material.name, pub: this.native.encode(material.pub) };
    if (material.kind === "lattice-private") {
      if (format === "pkcs8" && family.documents) {
        return this.native.latticeExport(material.name, "pkcs8", material.seed);
      }
      if (format === "raw-seed") return material.seed.slice().buffer;
      if (format === "jwk") {
        return Jwk.export(held.usages, held.extractable, {
          ...members,
          priv: this.native.encode(material.seed),
        });
      }
      if (format === "raw-public" || (format === "spki" && family.documents)) {
        throw new DOMException(
          `invalid export format for ${family.label} private key`,
          "InvalidAccessError",
        );
      }
      throw new DOMException(family.unsupported, "NotSupportedError");
    }
    if (format === "spki" && family.documents) {
      return this.native.latticeExport(material.name, "spki", material.pub);
    }
    if (format === "raw-public") return material.pub.slice().buffer;
    if (format === "jwk") return Jwk.export(held.usages, held.extractable, members);
    if (format === "raw-seed" || (format === "pkcs8" && family.documents)) {
      throw new DOMException(
        `invalid export format for ${family.label} public key`,
        "InvalidAccessError",
      );
    }
    throw new DOMException(family.unsupported, "NotSupportedError");
  }

  /** {@link Keyed} */
  sign(material: Material, name: LatticeName, context: Uint8Array, data: Uint8Array): ArrayBuffer {
    if (material.kind !== "lattice-private" || material.name !== name) return invalid();
    return this.native.latticeSign(name, material.seed, context, data);
  }

  /** {@link Keyed} */
  verify(
    material: Material,
    name: LatticeName,
    context: Uint8Array,
    signature: Uint8Array,
    data: Uint8Array,
  ): boolean {
    if (material.kind !== "lattice-public" || material.name !== name) return invalid();
    return this.native.latticeVerify(name, material.pub, context, data, signature);
  }

  /** {@link Keyed} */
  encapsulate(held: Held, name: LatticeName, usage: Usage): NativeEncapsulated {
    const material = held.material;
    if (material.kind !== "lattice-public" || material.name !== name) return invalid();
    Usages.require(held, usage);
    return this.native.latticeEncapsulate(name, material.pub);
  }

  /** {@link Keyed} */
  decapsulate(held: Held, name: LatticeName, usage: Usage, ciphertext: Uint8Array): Uint8Array {
    const material = held.material;
    if (material.kind !== "lattice-private" || material.name !== name) return invalid();
    Usages.require(held, usage);
    return new Uint8Array(this.native.latticeDecapsulate(name, material.seed, ciphertext));
  }
}
