import type { NativeCrypto, NativeEncapsulated, NativeRun } from "../../engine";
import { Uncatchable } from "../uncatchable";
import { Jwk } from "./jwk";
import {
  CURVES,
  type Hash,
  HASHES,
  type Held,
  Keyring,
  type LatticeName,
  type Material,
  type Named,
  type Pair,
  type PairMaterial,
  type Usage,
} from "./key";
import { Pairs } from "./pairs";
import { type Format, type KeyData, type Made, Secrets } from "./secret";
import { Serde, type Struct } from "./serde";
import { Usages } from "./usages";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

const FORMATS = ["raw", "pkcs8", "spki", "jwk", "raw-public", "raw-seed"] as const;
const FORMAT_NAMES: Record<Format, string> = {
  raw: "Raw",
  pkcs8: "Pkcs8",
  spki: "Spki",
  jwk: "Jwk",
  "raw-public": "RawPublic",
  "raw-seed": "RawSeed",
};
const NO_CONTEXT = new Uint8Array();
const I32_MAX = 2 ** 31 - 1;

/** {@link Keyed} */
type KeyAlgorithm =
  | (Extract<Pair, { family: "rsa" }> & { modulusLength: number; exponent: Uint8Array })
  | Exclude<Pair, { family: "rsa" }>
  | { family: "hmac"; hash: Hash; length: number | undefined }
  | (Extract<Named, { family: "aes" }> & { length: number })
  | Extract<Named, { family: "aes-kw" | "derivation" }>;

/** {@link Keyed} */
type Derivation =
  | { name: "PBKDF2"; hash: Hash; iterations: number; salt: Uint8Array }
  | { name: "HKDF"; hash: Hash; salt: Uint8Array; info: Uint8Array }
  | { name: "ECDH" | "X25519"; peer: Held };

/** {@link Keyed} */
type Cipher =
  | { name: "RSA-OAEP"; label: Uint8Array | undefined }
  | { name: "AES-CTR"; counter: Uint8Array; length: number }
  | { name: "AES-CBC"; iv: Uint8Array }
  | {
      name: "AES-GCM";
      iv: Uint8Array;
      additional: Uint8Array | undefined;
      tagLength: number | undefined;
    };

/** {@link Keyed} */
type Scheme =
  | { name: "RSASSA-PKCS1-v1_5" | "HMAC" | "Ed25519"; parameter: null }
  | { name: "RSA-PSS"; parameter: number }
  | { name: "ECDSA"; parameter: Hash }
  | { name: LatticeName; parameter: Uint8Array };

/** {@link Keyed} */
type Derived = Extract<KeyAlgorithm, { family: "hmac" | "aes" | "aes-kw" }>;

const invalid = (): never => {
  throw new DOMException("invalid algorithm for key", "InvalidAccessError");
};

const unrecognized = (name: string): never => {
  throw new DOMException(`Unrecognized or invalid algorithm ${name}`, "NotSupportedError");
};

/** {@link Keyed} */
export class Subtle {
  readonly keyring = new Keyring();
  readonly secrets: Secrets;
  readonly pairs: Pairs;

  constructor(
    readonly native: NativeCrypto,
    readonly run: NativeRun,
  ) {
    this.secrets = new Secrets(native);
    this.pairs = new Pairs(native);
  }

  /** {@link Keyed} */
  static named(value: unknown): string {
    let text: string;
    if (typeof value === "string") {
      text = value;
    } else if ((typeof value === "object" && value !== null) || typeof value === "function") {
      const name: unknown = Reflect.get(value, "name");
      if (name === undefined) throw new TypeError("'name' missing in algorithm");
      text = name === null ? "null" : Array.prototype.join.call([name], "");
    } else {
      throw new DOMException("Unrecognized or invalid algorithm", "NotSupportedError");
    }
    return text.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
  }

  private static hash(fields: Struct): Hash {
    return fields.read("hash", (value) => Serde.nullary(value, HASHES)) ?? Serde.missing("hash");
  }

  private unimplemented(operation: string, algorithm: string): never {
    const suggestion =
      "Consider calling an action defined in Node.js instead (https://docs.convex.dev/functions/actions).";
    return new Uncatchable(this.run).fail(
      `Not implemented: crypto.subtle.${operation} for ${algorithm}. ${suggestion}`,
    );
  }

  /** {@link Keyed} */
  private algorithm(value: unknown): { name: string; found: Named | null } {
    const name = Subtle.named(value);
    return { name, found: this.native.algorithm(name) };
  }

  digest(algorithm: unknown, data: unknown): ArrayBuffer {
    const { name, found } = this.algorithm(algorithm);
    const hash = found?.family === "hash" ? found.name : unrecognized(name);
    return this.native.digest(hash, Serde.view(data));
  }

  private keyAlgorithm(value: unknown, generate: boolean): KeyAlgorithm {
    const { name, found } = this.algorithm(value);
    switch (found?.family) {
      case "rsa": {
        const fields = Serde.struct(value);
        if (!generate) {
          const hash = Subtle.hash(fields);
          return { ...found, hash, modulusLength: 0, exponent: new Uint8Array() };
        }
        const modulusLength = fields.read("modulusLength", (inner) => Serde.unsigned(inner, 32));
        const exponent = fields.read("publicExponent", Serde.buffer);
        const hash = fields.read("hash", (inner) => Serde.nullary(inner, HASHES));
        return {
          ...found,
          modulusLength: modulusLength ?? Serde.missing("modulusLength"),
          exponent: exponent ?? Serde.missing("publicExponent"),
          hash: hash ?? Serde.missing("hash"),
        };
      }
      case "ec": {
        const fields = Serde.struct(value);
        const curve = fields.read("namedCurve", (inner) => Serde.variant(inner, CURVES));
        return { ...found, curve: curve ?? Serde.missing("namedCurve") };
      }
      case "hmac":
        return { family: "hmac", ...Subtle.hmacParams(value) };
      case "aes":
        return { ...found, length: generate ? Subtle.aesParams(value) : 0 };
      case "derivation":
        return generate ? unrecognized(name) : found;
      case "aes-kw":
      case "okp":
      case "dsa":
      case "kem":
      case "hybrid":
        return found;
      default:
        return unrecognized(name);
    }
  }

  private static hmacParams(value: unknown): { hash: Hash; length: number | undefined } {
    const fields = Serde.struct(value);
    const hash = fields.read("hash", (inner) => Serde.nullary(inner, HASHES));
    const length = fields.read("length", (inner) =>
      Serde.optional(inner, (bits) => Serde.unsigned(bits, 32)),
    );
    return { hash: hash ?? Serde.missing("hash"), length };
  }

  private static aesParams(value: unknown): number {
    return (
      Serde.struct(value).read("length", (inner) => Serde.unsigned(inner, 16)) ??
      Serde.missing("length")
    );
  }

  importKey(
    format: unknown,
    keyData: unknown,
    algorithm: unknown,
    extractable: boolean,
    keyUsages: unknown,
  ): object {
    const form = Serde.variant(format, FORMATS);
    const data: KeyData =
      keyData instanceof ArrayBuffer || ArrayBuffer.isView(keyData)
        ? Serde.buffer(keyData)
        : Jwk.decode(keyData);
    const parsed = this.keyAlgorithm(algorithm, false);
    const usages = Usages.decode(keyUsages);
    if ((form === "jwk") !== data instanceof Jwk) {
      throw new TypeError(`wrong keyData for format ${FORMAT_NAMES[form]}`);
    }
    const made = this.imported(form, data, parsed, extractable, usages);
    Usages.useless(made.held.type, made.held.usages);
    return this.keyring.mint(made.held, made.shown);
  }

  private imported(
    format: Format,
    data: KeyData,
    algorithm: KeyAlgorithm,
    extractable: boolean,
    usages: Usage[],
  ): Made {
    switch (algorithm.family) {
      case "hmac":
        return this.secrets.importHmac(
          format,
          data,
          algorithm.hash,
          algorithm.length,
          extractable,
          usages,
        );
      case "aes":
        return this.secrets.importAes(format, data, algorithm.name, extractable, usages);
      case "aes-kw":
        return this.unimplemented("importKey", "AES-KW");
      case "derivation":
        return this.secrets.importDerivation(algorithm.name, format, data, extractable, usages);
      default:
        return this.pairs.import(format, data, algorithm, extractable, usages);
    }
  }

  exportKey(format: unknown, key: unknown): ArrayBuffer | Record<string, unknown> {
    const form = Serde.variant(format, FORMATS);
    const held = this.keyring.read(key);
    const material = held.material;
    if (material.family === "derivation") {
      throw new DOMException(`${material.name} keys are not exportable`, "NotSupportedError");
    }
    if (!held.extractable) throw new DOMException("key is not extractable", "InvalidAccessError");
    return material.family === "hmac" || material.family === "aes"
      ? this.secrets.export(form, material, held)
      : this.pairs.export(form, material, held);
  }

  generateKey(algorithm: unknown, extractable: boolean, keyUsages: unknown): object {
    const parsed = this.keyAlgorithm(algorithm, true);
    const usages = Usages.decode(keyUsages);
    this.native.entropy();
    switch (parsed.family) {
      case "rsa":
        return this.pair(
          this.pairs.generate(parsed, parsed.modulusLength, parsed.exponent, extractable, usages),
        );
      case "hmac":
        return this.single(
          this.secrets.generateHmac(parsed.hash, parsed.length, extractable, usages),
        );
      case "aes":
        return this.single(
          this.secrets.generateAes(parsed.name, parsed.length, extractable, usages),
        );
      case "aes-kw":
        return this.unimplemented("generateKey", "AES-KW");
      case "derivation":
        return unrecognized("");
      default:
        return this.pair(this.pairs.generate(parsed, null, null, extractable, usages));
    }
  }

  private single(made: Made): object {
    Usages.useless(made.held.type, made.held.usages);
    return this.keyring.mint(made.held, made.shown);
  }

  private pair(pair: { privateKey: Made; publicKey: Made }): object {
    Usages.useless(pair.privateKey.held.type, pair.privateKey.held.usages);
    return {
      privateKey: this.keyring.mint(pair.privateKey.held, pair.privateKey.shown),
      publicKey: this.keyring.mint(pair.publicKey.held, pair.publicKey.shown),
    };
  }

  private cipher(value: unknown): Cipher {
    const { found } = this.algorithm(value);
    switch (found?.name) {
      case "RSA-OAEP": {
        const fields = Serde.struct(value);
        const label = fields.read("label", (inner) => Serde.optional(inner, Serde.buffer));
        return { name: "RSA-OAEP", label };
      }
      case "AES-CTR": {
        const fields = Serde.struct(value);
        const counter = fields.read("counter", Serde.buffer);
        const length = fields.read("length", (inner) => Serde.unsigned(inner, 8));
        return {
          name: "AES-CTR",
          counter: counter ?? Serde.missing("counter"),
          length: length ?? Serde.missing("length"),
        };
      }
      case "AES-CBC":
        return {
          name: "AES-CBC",
          iv: Serde.struct(value).read("iv", Serde.buffer) ?? Serde.missing("iv"),
        };
      case "AES-GCM": {
        const fields = Serde.struct(value);
        const iv = fields.read("iv", Serde.buffer);
        const additional = fields.read("additionalData", (inner) =>
          Serde.optional(inner, Serde.buffer),
        );
        const tagLength = fields.read("tagLength", (inner) =>
          Serde.optional(inner, (bits) => Serde.unsigned(bits, 8)),
        );
        return { name: "AES-GCM", iv: iv ?? Serde.missing("iv"), additional, tagLength };
      }
      default:
        return invalid();
    }
  }

  encrypt(algorithm: unknown, key: unknown, data: unknown): ArrayBuffer {
    return this.crypt(true, algorithm, key, data);
  }

  decrypt(algorithm: unknown, key: unknown, data: unknown): ArrayBuffer {
    return this.crypt(false, algorithm, key, data);
  }

  private crypt(encrypt: boolean, algorithm: unknown, key: unknown, data: unknown): ArrayBuffer {
    const params = this.cipher(algorithm);
    const held = this.keyring.read(key);
    const bytes = Serde.buffer(data);
    Usages.require(held, encrypt ? "encrypt" : "decrypt");
    const material = held.material;
    switch (params.name) {
      case "RSA-OAEP": {
        if (material.family !== "rsa" || material.name !== params.name) return invalid();
        const label = params.label ?? null;
        if (!encrypt) {
          const secret = material.secret ?? invalid();
          return this.native.rsaDecrypt(secret, material.hash, label, bytes);
        }
        if (material.secret !== null) return invalid();
        const { public: modulus, exponent, hash } = material;
        return this.native.rsaEncrypt(modulus, exponent, hash, label, bytes);
      }
      case "AES-CTR":
        if (material.name !== params.name) return invalid();
        return this.secrets.aesCtr(material.secret, params.counter, params.length, bytes);
      case "AES-CBC":
        if (material.name !== params.name) return invalid();
        return this.secrets.aesCbc(encrypt, material.secret, params.iv, bytes);
      case "AES-GCM":
        if (material.name !== params.name) return invalid();
        return this.secrets.aesGcm(
          encrypt,
          material.secret,
          params.iv,
          params.additional,
          params.tagLength,
          bytes,
        );
    }
  }

  private signing(value: unknown): Scheme {
    const { found } = this.algorithm(value);
    if (found?.family === "dsa") {
      const context =
        typeof value === "string"
          ? undefined
          : Serde.struct(value).read("context", (inner) => Serde.optional(inner, Serde.buffer));
      return { name: found.name, parameter: context ?? NO_CONTEXT };
    }
    switch (found?.name) {
      case "RSASSA-PKCS1-v1_5":
      case "HMAC":
      case "Ed25519":
        return { name: found.name, parameter: null };
      case "RSA-PSS": {
        const fields = Serde.struct(value);
        const salt = fields.read("saltLength", (inner) => Serde.unsigned(inner, 32));
        return { name: "RSA-PSS", parameter: salt ?? Serde.missing("saltLength") };
      }
      case "ECDSA":
        return { name: "ECDSA", parameter: Subtle.hash(Serde.struct(value)) };
      default:
        return invalid();
    }
  }

  /** {@link Keyed} */
  private static pairOf(material: Material, name: string): PairMaterial {
    return material.family !== "hmac" &&
      material.family !== "aes" &&
      material.family !== "derivation" &&
      material.name === name
      ? material
      : invalid();
  }

  private static salt(salt: number): void {
    if (salt > I32_MAX) throw new DOMException("invalid saltLength", "OperationError");
  }

  sign(algorithm: unknown, key: unknown, data: unknown): ArrayBuffer {
    const scheme = this.signing(algorithm);
    const held = this.keyring.read(key);
    const bytes = Serde.buffer(data);
    Usages.require(held, "sign");
    const material = held.material;
    if (scheme.name === "HMAC") {
      if (material.family !== "hmac") return invalid();
      return this.native.sign(scheme.name, material.secret, bytes, material.hash, null);
    }
    const pair = Subtle.pairOf(material, scheme.name);
    const secret = pair.secret ?? invalid();
    if (scheme.name === "ECDSA" || scheme.name === "RSA-PSS") this.native.entropy();
    if (scheme.name === "RSA-PSS") Subtle.salt(scheme.parameter);
    const hash = pair.family === "rsa" ? pair.hash : null;
    return this.native.sign(Pairs.operand(pair), secret, bytes, hash, scheme.parameter);
  }

  verify(algorithm: unknown, key: unknown, signature: unknown, data: unknown): boolean {
    const scheme = this.signing(algorithm);
    const held = this.keyring.read(key);
    const signed = Serde.buffer(signature);
    const bytes = Serde.buffer(data);
    Usages.require(held, "verify");
    const material = held.material;
    if (scheme.name === "HMAC") {
      if (material.family !== "hmac") return invalid();
      const { secret, hash } = material;
      return this.native.verify(scheme.name, secret, bytes, hash, null, signed, null);
    }
    const pair = Subtle.pairOf(material, scheme.name);
    if (pair.secret !== null) return invalid();
    if (scheme.name === "RSA-PSS") Subtle.salt(scheme.parameter);
    return this.native.verify(
      Pairs.operand(pair),
      pair.public,
      bytes,
      pair.family === "rsa" ? pair.hash : null,
      scheme.parameter,
      signed,
      pair.exponent,
    );
  }

  private derivation(value: unknown): Derivation {
    const { name, found } = this.algorithm(value);
    switch (found?.name) {
      case "PBKDF2": {
        const fields = Serde.struct(value);
        const hash = fields.read("hash", (inner) => Serde.nullary(inner, HASHES));
        const iterations = fields.read("iterations", (inner) => Serde.unsigned(inner, 32));
        const salt = fields.read("salt", Serde.buffer);
        return {
          name: "PBKDF2",
          hash: hash ?? Serde.missing("hash"),
          iterations: iterations ?? Serde.missing("iterations"),
          salt: salt ?? Serde.missing("salt"),
        };
      }
      case "HKDF": {
        const fields = Serde.struct(value);
        const hash = fields.read("hash", (inner) => Serde.nullary(inner, HASHES));
        const salt = fields.read("salt", Serde.buffer);
        const info = fields.read("info", Serde.buffer);
        return {
          name: "HKDF",
          hash: hash ?? Serde.missing("hash"),
          salt: salt ?? Serde.missing("salt"),
          info: info ?? Serde.missing("info"),
        };
      }
      case "ECDH":
      case "X25519":
        if ((typeof value !== "object" && typeof value !== "function") || value === null) {
          throw new TypeError("algorithm requires 'public' parameter");
        }
        return { name: found.name, peer: this.keyring.read(Reflect.get(value, "public")) };
      default:
        return unrecognized(name);
    }
  }

  /** {@link Keyed} */
  private static derives(params: Derivation, material: Material): void {
    const fits =
      params.name === "ECDH"
        ? material.family === "ec" && material.secret !== null
        : params.name === "X25519"
          ? material.name === "X25519" && material.secret !== null
          : material.name === params.name;
    if (!fits) invalid();
  }

  private bits(params: Derivation, held: Held, length: number | undefined): Uint8Array {
    switch (params.name) {
      case "PBKDF2":
        return this.secrets.pbkdf2(
          held.material,
          params.hash,
          params.iterations,
          params.salt,
          length,
        );
      case "HKDF":
        return this.secrets.hkdf(held.material, params.hash, params.salt, params.info, length);
      case "ECDH":
        return Subtle.truncated(this.agreed(held.material, params.peer.material), length);
      case "X25519":
        return Subtle.truncated(this.exchanged(held.material, params.peer.material), length);
    }
  }

  /** {@link Keyed} */
  private agreed(base: Material, peer: Material): Uint8Array {
    if (base.family !== "ec" || base.secret === null) {
      throw new DOMException("Base key must be an EC private key", "InvalidAccessError");
    }
    if (base.name !== "ECDH")
      throw new DOMException("Base key algorithm must be ECDH", "InvalidAccessError");
    if (peer.family !== "ec" || peer.secret !== null) {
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
    return new Uint8Array(this.native.derive(base.curve, base.secret, peer.public));
  }

  /** {@link Keyed} */
  private exchanged(base: Material, peer: Material): Uint8Array {
    if (base.name !== "X25519" || base.secret === null) {
      throw new DOMException("Base key must be an X25519 private key", "InvalidAccessError");
    }
    if (peer.name !== "X25519" || peer.secret !== null) {
      throw new DOMException("Public key must be an X25519 public key", "InvalidAccessError");
    }
    return new Uint8Array(this.native.derive(base.name, base.secret, peer.public));
  }

  /** {@link Keyed} */
  private static truncated(secret: Uint8Array, length: number | undefined): Uint8Array {
    if (length === undefined) return secret;
    if (length % 8 !== 0)
      throw new DOMException("length must be a multiple of 8", "OperationError");
    if (length > secret.length * 8) {
      throw new DOMException(
        `requested length ${length} exceeds shared secret length ${secret.length * 8}`,
        "OperationError",
      );
    }
    return secret.slice(0, length / 8);
  }

  deriveBits(algorithm: unknown, baseKey: unknown, length: unknown): ArrayBuffer {
    const params = this.derivation(algorithm);
    const held = this.keyring.read(baseKey);
    const bits = Serde.optional(length, Serde.size);
    Subtle.derives(params, held.material);
    Usages.require(held, "deriveBits");
    return this.bits(params, held, bits).slice().buffer;
  }

  private derived(value: unknown): Derived {
    const { name, found } = this.algorithm(value);
    switch (found?.family) {
      case "hmac":
        return { family: "hmac", ...Subtle.hmacParams(value) };
      case "aes":
        return { ...found, length: Subtle.aesParams(value) };
      case "aes-kw":
        return found;
      default:
        return unrecognized(name);
    }
  }

  deriveKey(
    algorithm: unknown,
    baseKey: unknown,
    derivedKeyType: unknown,
    extractable: boolean,
    keyUsages: unknown,
  ): object {
    const params = this.derivation(algorithm);
    const held = this.keyring.read(baseKey);
    const derived = this.derived(derivedKeyType);
    const usages = Usages.decode(keyUsages);
    Subtle.derives(params, held.material);
    Usages.require(held, "deriveKey");
    if (derived.family === "aes-kw") return this.unimplemented("deriveKey", "AES-KW");
    const length =
      derived.family === "hmac"
        ? Secrets.hmacLength(derived.hash, derived.length, "derive")
        : Secrets.aesLength(derived.length);
    const secret = this.bits(params, held, length);
    const made =
      derived.family === "hmac"
        ? this.secrets.importHmac("raw", secret, derived.hash, derived.length, extractable, usages)
        : this.secrets.importAes("raw", secret, derived.name, extractable, usages);
    Usages.useless(made.held.type, made.held.usages);
    return this.keyring.mint(made.held, made.shown);
  }

  private kem(value: unknown): LatticeName {
    const { name, found } = this.algorithm(value);
    return found?.family === "kem" || found?.family === "hybrid" ? found.name : unrecognized(name);
  }

  /** {@link Keyed} */
  private shared(
    secret: Uint8Array,
    algorithm: KeyAlgorithm,
    extractable: boolean,
    usages: Usage[],
  ): object {
    if (
      algorithm.family !== "hmac" &&
      algorithm.family !== "aes" &&
      algorithm.family !== "aes-kw" &&
      algorithm.family !== "derivation"
    ) {
      throw new DOMException("shared key algorithm does not have secret keys", "NotSupportedError");
    }
    return this.single(this.imported("raw", secret, algorithm, extractable, usages));
  }

  /** {@link Keyed} */
  private encapsulated(held: Held, name: LatticeName, usage: Usage): NativeEncapsulated {
    const pair = Subtle.pairOf(held.material, name);
    if (pair.secret !== null) return invalid();
    Usages.require(held, usage);
    return this.native.encapsulate(name, pair.public);
  }

  /** {@link Keyed} */
  private decapsulated(
    held: Held,
    name: LatticeName,
    usage: Usage,
    ciphertext: Uint8Array,
  ): Uint8Array {
    const secret = Subtle.pairOf(held.material, name).secret ?? invalid();
    Usages.require(held, usage);
    return new Uint8Array(this.native.decapsulate(name, secret, ciphertext));
  }

  encapsulateBits(algorithm: unknown, key: unknown): Record<string, ArrayBuffer> {
    const name = this.kem(algorithm);
    const held = this.keyring.read(key);
    const encapsulated = this.encapsulated(held, name, "encapsulateBits");
    return {
      sharedKey: encapsulated.sharedKey.slice().buffer,
      ciphertext: encapsulated.ciphertext.slice().buffer,
    };
  }

  encapsulateKey(
    algorithm: unknown,
    key: unknown,
    sharedKeyAlgorithm: unknown,
    extractable: boolean,
    keyUsages: unknown,
  ): Record<string, object> {
    const name = this.kem(algorithm);
    const held = this.keyring.read(key);
    const shared = this.keyAlgorithm(sharedKeyAlgorithm, false);
    const usages = Usages.decode(keyUsages);
    const encapsulated = this.encapsulated(held, name, "encapsulateKey");
    return {
      sharedKey: this.shared(encapsulated.sharedKey, shared, extractable, usages),
      ciphertext: encapsulated.ciphertext.slice().buffer,
    };
  }

  decapsulateBits(algorithm: unknown, key: unknown, ciphertext: unknown): ArrayBuffer {
    const name = this.kem(algorithm);
    const held = this.keyring.read(key);
    const bytes = Serde.buffer(ciphertext);
    return this.decapsulated(held, name, "decapsulateBits", bytes).slice().buffer;
  }

  decapsulateKey(
    algorithm: unknown,
    key: unknown,
    ciphertext: unknown,
    sharedKeyAlgorithm: unknown,
    extractable: boolean,
    keyUsages: unknown,
  ): object {
    const name = this.kem(algorithm);
    const held = this.keyring.read(key);
    const bytes = Serde.buffer(ciphertext);
    const shared = this.keyAlgorithm(sharedKeyAlgorithm, false);
    const usages = Usages.decode(keyUsages);
    const secret = this.decapsulated(held, name, "decapsulateKey", bytes);
    return this.shared(secret, shared, extractable, usages);
  }
}
