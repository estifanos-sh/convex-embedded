import type { NativeCrypto, NativeRun, OkpCurve } from "../../engine";
import { Uncatchable } from "../uncatchable";
import { Curves } from "./curve";
import { Edwards } from "./edwards";
import { Jwk } from "./jwk";
import {
  type AesName,
  type Curve,
  CURVES,
  type EcName,
  type Hash,
  HASHES,
  type Held,
  Keyring,
  type Material,
  type RsaName,
  type Usage,
} from "./key";
import { Rsa } from "./rsa";
import { type Format, type KeyData, type Made, Secrets } from "./secret";
import { Serde, type Struct } from "./serde";
import { Usages } from "./usages";

const FORMATS = ["raw", "pkcs8", "spki", "jwk"] as const;
const FORMAT_NAMES: Record<Format, string> = {
  raw: "Raw",
  pkcs8: "Pkcs8",
  spki: "Spki",
  jwk: "Jwk",
};
const AES_NAMES: Record<string, AesName> = {
  "aes-ctr": "AES-CTR",
  "aes-cbc": "AES-CBC",
  "aes-gcm": "AES-GCM",
};
const RSA_NAMES: Record<string, RsaName> = {
  "rsassa-pkcs1-v1_5": "RSASSA-PKCS1-v1_5",
  "rsa-pss": "RSA-PSS",
  "rsa-oaep": "RSA-OAEP",
};
const EC_NAMES: Record<string, EcName> = { ecdsa: "ECDSA", ecdh: "ECDH" };
const DIGESTS: Record<string, Hash> = {
  "sha-1": "SHA-1",
  "sha-256": "SHA-256",
  "sha-384": "SHA-384",
  "sha-512": "SHA-512",
};

/** What `importKey` and `generateKey` read an algorithm as (Convex's `ImportKeyAlgorithm`, `KeyGenParams`). */
type KeyAlgorithm =
  | { kind: "rsa"; name: RsaName; hash: Hash; modulusLength: number; exponent: Uint8Array }
  | { kind: "ec"; name: EcName; curve: Curve }
  | { kind: "hmac"; hash: Hash; length: number | undefined }
  | { kind: "aes"; name: AesName; length: number }
  | { kind: "aes-kw" }
  | { kind: "pbkdf2" | "hkdf" }
  | { kind: "okp"; curve: OkpCurve };

/** What `deriveBits` and `deriveKey` read an algorithm as (Convex's `KeyDeriveParams`). */
type Derivation =
  | { kind: "pbkdf2"; hash: Hash; iterations: number; salt: Uint8Array }
  | { kind: "hkdf"; hash: Hash; salt: Uint8Array; info: Uint8Array }
  | { kind: "ecdh" | "x25519"; peer: Held };

/** What `encrypt` and `decrypt` read an algorithm as (Convex's `EncryptDecryptAlgorithm`). */
type Cipher =
  | { kind: "rsa-oaep"; label: Uint8Array | undefined }
  | { kind: "aes-ctr"; counter: Uint8Array; length: number }
  | { kind: "aes-cbc"; iv: Uint8Array }
  | {
      kind: "aes-gcm";
      iv: Uint8Array;
      additional: Uint8Array | undefined;
      tagLength: number | undefined;
    };

/** What `sign` and `verify` read an algorithm as (Convex's `SignVerifyAlgorithm`). */
type Signing =
  | { kind: "RSASSA-PKCS1-v1_5" | "RSA-PSS"; salt: number }
  | { kind: "ecdsa"; hash: Hash }
  | { kind: "hmac" | "ed25519" };

/** What `deriveKey` makes (Convex's `DerivedKeyAlgorithm`). */
type Derived =
  | { kind: "hmac"; hash: Hash; length: number | undefined }
  | { kind: "aes"; name: AesName; length: number }
  | { kind: "aes-kw" };

const invalid = (): never => {
  throw new DOMException("invalid algorithm for key", "InvalidAccessError");
};

const unrecognized = (name: string): never => {
  throw new DOMException(`Unrecognized or invalid algorithm ${name}`, "NotSupportedError");
};

/**
 * `crypto.subtle`'s operations as Convex's ops perform them (`isolate/src/ops/subtle_crypto`, and
 * the newer release the gate deploys to): each reads its arguments in order through serde_v8,
 * checks the key against the algorithm and its usages, and computes through `__native.crypto`.
 * Cryptographic randomness is refused where Convex's `crypto_rng` refuses it, before what Convex
 * checks after drawing it.
 */
export class Subtle {
  readonly keyring = new Keyring();
  readonly secrets: Secrets;
  readonly rsa: Rsa;
  readonly curves: Curves;
  readonly edwards: Edwards;

  constructor(
    readonly native: NativeCrypto,
    readonly run: NativeRun,
  ) {
    this.secrets = new Secrets(native);
    this.rsa = new Rsa(native);
    this.curves = new Curves(native);
    this.edwards = new Edwards(native);
  }

  /** Convex's `get_name`: an algorithm's name, ASCII-lowercased. */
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

  digest(algorithm: unknown, data: unknown): ArrayBuffer {
    const name = Subtle.named(algorithm);
    const hash = DIGESTS[name] ?? unrecognized(name);
    return this.native.digest(hash, Serde.buffer(data));
  }

  private keyAlgorithm(value: unknown, generate: boolean): KeyAlgorithm {
    const name = Subtle.named(value);
    const rsa = RSA_NAMES[name];
    if (rsa !== undefined) {
      const fields = Serde.struct(value);
      if (!generate)
        return {
          kind: "rsa",
          name: rsa,
          hash: Subtle.hash(fields),
          modulusLength: 0,
          exponent: new Uint8Array(),
        };
      const modulusLength = fields.read("modulusLength", (inner) => Serde.unsigned(inner, 32));
      const exponent = fields.read("publicExponent", Serde.buffer);
      const hash = fields.read("hash", (inner) => Serde.nullary(inner, HASHES));
      return {
        kind: "rsa",
        name: rsa,
        modulusLength: modulusLength ?? Serde.missing("modulusLength"),
        exponent: exponent ?? Serde.missing("publicExponent"),
        hash: hash ?? Serde.missing("hash"),
      };
    }
    const ec = EC_NAMES[name];
    if (ec !== undefined) {
      const curve = Serde.struct(value).read("namedCurve", (inner) => Serde.variant(inner, CURVES));
      return { kind: "ec", name: ec, curve: curve ?? Serde.missing("namedCurve") };
    }
    if (name === "hmac") return { kind: "hmac", ...Subtle.hmacParams(value) };
    const aes = AES_NAMES[name];
    if (aes !== undefined) {
      if (!generate) return { kind: "aes", name: aes, length: 0 };
      return { kind: "aes", name: aes, length: Subtle.aesParams(value) };
    }
    if (name === "aes-kw") return { kind: "aes-kw" };
    if (!generate && (name === "pbkdf2" || name === "hkdf")) return { kind: name };
    if (name === "ed25519") return { kind: "okp", curve: "Ed25519" };
    if (name === "x25519") return { kind: "okp", curve: "X25519" };
    return unrecognized(name);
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
    switch (algorithm.kind) {
      case "rsa":
        return this.rsa.import(format, data, algorithm.name, algorithm.hash, extractable, usages);
      case "ec":
        return this.curves.import(
          format,
          data,
          algorithm.name,
          algorithm.curve,
          extractable,
          usages,
        );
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
      case "pbkdf2":
      case "hkdf":
        return this.secrets.importDerivation(algorithm.kind, format, data, extractable, usages);
      case "okp":
        return this.edwards.import(format, data, algorithm.curve, extractable, usages);
    }
  }

  exportKey(format: unknown, key: unknown): ArrayBuffer | Record<string, unknown> {
    const form = Serde.variant(format, FORMATS);
    const held = this.keyring.read(key);
    const kind = held.material.kind;
    if (kind === "pbkdf2" || kind === "hkdf") {
      const name = kind === "pbkdf2" ? "PBKDF2" : "HKDF";
      throw new DOMException(`${name} keys are not exportable`, "NotSupportedError");
    }
    if (!held.extractable) throw new DOMException("key is not extractable", "InvalidAccessError");
    switch (held.material.kind) {
      case "rsa-private":
      case "rsa-public":
        return this.rsa.export(form, held);
      case "ec-private":
      case "ec-public":
        return this.curves.export(form, held);
      case "ed25519-private":
      case "ed25519-public":
        return this.edwards.export(form, held, "Ed25519");
      case "x25519-private":
      case "x25519-public":
        return this.edwards.export(form, held, "X25519");
      default:
        return this.secrets.export(form, held);
    }
  }

  generateKey(algorithm: unknown, extractable: boolean, keyUsages: unknown): object {
    const parsed = this.keyAlgorithm(algorithm, true);
    const usages = Usages.decode(keyUsages);
    this.native.entropy();
    switch (parsed.kind) {
      case "rsa":
        return this.pair(
          this.rsa.generate(
            parsed.name,
            parsed.modulusLength,
            parsed.exponent,
            parsed.hash,
            extractable,
            usages,
          ),
        );
      case "ec":
        return this.pair(this.curves.generate(parsed.name, parsed.curve, extractable, usages));
      case "okp":
        return this.pair(this.edwards.generate(parsed.curve, extractable, usages));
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
      default:
        return unrecognized("");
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
    const name = Subtle.named(value);
    if (name === "rsa-oaep") {
      return {
        kind: name,
        label: Serde.struct(value).read("label", (inner) => Serde.optional(inner, Serde.buffer)),
      };
    }
    if (name === "aes-ctr") {
      const fields = Serde.struct(value);
      const counter = fields.read("counter", Serde.buffer);
      const length = fields.read("length", (inner) => Serde.unsigned(inner, 8));
      return {
        kind: name,
        counter: counter ?? Serde.missing("counter"),
        length: length ?? Serde.missing("length"),
      };
    }
    if (name === "aes-cbc") {
      return {
        kind: name,
        iv: Serde.struct(value).read("iv", Serde.buffer) ?? Serde.missing("iv"),
      };
    }
    if (name === "aes-gcm") {
      const fields = Serde.struct(value);
      const iv = fields.read("iv", Serde.buffer);
      const additional = fields.read("additionalData", (inner) =>
        Serde.optional(inner, Serde.buffer),
      );
      const tagLength = fields.read("tagLength", (inner) =>
        Serde.optional(inner, (bits) => Serde.unsigned(bits, 8)),
      );
      return { kind: name, iv: iv ?? Serde.missing("iv"), additional, tagLength };
    }
    return invalid();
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
    switch (params.kind) {
      case "rsa-oaep":
        return encrypt
          ? this.rsa.encrypt(material, params.label, bytes)
          : this.rsa.decrypt(material, params.label, bytes);
      case "aes-ctr":
        return this.secrets.aesCtr(Subtle.aes(material), params.counter, params.length, bytes);
      case "aes-cbc":
        return this.secrets.aesCbc(encrypt, Subtle.aes(material), params.iv, bytes);
      case "aes-gcm":
        return this.secrets.aesGcm(
          encrypt,
          Subtle.aes(material),
          params.iv,
          params.additional,
          params.tagLength,
          bytes,
        );
    }
  }

  /** An AES key's material; any other key is the wrong one for an AES algorithm. */
  private static aes(material: Material): Material {
    return material.kind === "aes" ? material : invalid();
  }

  private signing(value: unknown): Signing {
    const name = Subtle.named(value);
    if (name === "rsassa-pkcs1-v1_5") return { kind: "RSASSA-PKCS1-v1_5", salt: 0 };
    if (name === "rsa-pss") {
      const salt = Serde.struct(value).read("saltLength", (inner) => Serde.unsigned(inner, 32));
      return { kind: "RSA-PSS", salt: salt ?? Serde.missing("saltLength") };
    }
    if (name === "ecdsa") return { kind: "ecdsa", hash: Subtle.hash(Serde.struct(value)) };
    if (name === "hmac" || name === "ed25519") return { kind: name };
    return invalid();
  }

  sign(algorithm: unknown, key: unknown, data: unknown): ArrayBuffer {
    const params = this.signing(algorithm);
    const held = this.keyring.read(key);
    const bytes = Serde.buffer(data);
    Usages.require(held, "sign");
    const material = held.material;
    switch (params.kind) {
      case "RSASSA-PKCS1-v1_5":
      case "RSA-PSS":
        if (material.kind !== "rsa-private") return invalid();
        return this.rsa.sign(material, params.kind, params.salt, bytes);
      case "ecdsa":
        return this.curves.sign(material, params.hash, bytes);
      case "hmac":
        if (material.kind !== "hmac") return invalid();
        return this.native.hmac(material.hash, material.secret, bytes);
      case "ed25519":
        if (material.kind !== "ed25519-private") return invalid();
        return this.native.edSign(material.secret, bytes);
    }
  }

  verify(algorithm: unknown, key: unknown, signature: unknown, data: unknown): boolean {
    const params = this.signing(algorithm);
    const held = this.keyring.read(key);
    const signed = Serde.buffer(signature);
    const bytes = Serde.buffer(data);
    Usages.require(held, "verify");
    const material = held.material;
    switch (params.kind) {
      case "RSASSA-PKCS1-v1_5":
      case "RSA-PSS":
        if (material.kind !== "rsa-public") return invalid();
        return this.rsa.verify(material, params.kind, params.salt, signed, bytes);
      case "ecdsa":
        return this.curves.verify(material, params.hash, signed, bytes);
      case "hmac":
        if (material.kind !== "hmac") return invalid();
        return this.native.hmacVerify(material.hash, material.secret, bytes, signed);
      case "ed25519":
        if (material.kind !== "ed25519-public") return invalid();
        return this.native.edVerify(material.x, signed, bytes);
    }
  }

  private derivation(value: unknown): Derivation {
    const name = Subtle.named(value);
    if (name === "pbkdf2") {
      const fields = Serde.struct(value);
      const hash = fields.read("hash", (inner) => Serde.nullary(inner, HASHES));
      const iterations = fields.read("iterations", (inner) => Serde.unsigned(inner, 32));
      const salt = fields.read("salt", Serde.buffer);
      return {
        kind: name,
        hash: hash ?? Serde.missing("hash"),
        iterations: iterations ?? Serde.missing("iterations"),
        salt: salt ?? Serde.missing("salt"),
      };
    }
    if (name === "hkdf") {
      const fields = Serde.struct(value);
      const hash = fields.read("hash", (inner) => Serde.nullary(inner, HASHES));
      const salt = fields.read("salt", Serde.buffer);
      const info = fields.read("info", Serde.buffer);
      return {
        kind: name,
        hash: hash ?? Serde.missing("hash"),
        salt: salt ?? Serde.missing("salt"),
        info: info ?? Serde.missing("info"),
      };
    }
    if (name === "ecdh" || name === "x25519") {
      if ((typeof value !== "object" && typeof value !== "function") || value === null) {
        throw new TypeError("algorithm requires 'public' parameter");
      }
      return { kind: name, peer: this.keyring.read(Reflect.get(value, "public")) };
    }
    return unrecognized(name);
  }

  /** Whether `material` is a key `params` derives from (Convex's `invalid algorithm for key` otherwise). */
  private static derives(params: Derivation, material: Material): void {
    const fits =
      params.kind === "ecdh"
        ? material.kind === "ec-private"
        : params.kind === "x25519"
          ? material.kind === "x25519-private"
          : material.kind === params.kind;
    if (!fits) invalid();
  }

  private bits(params: Derivation, held: Held, length: number | undefined): Uint8Array {
    switch (params.kind) {
      case "pbkdf2":
        return this.secrets.pbkdf2(
          held.material,
          params.hash,
          params.iterations,
          params.salt,
          length,
        );
      case "hkdf":
        return this.secrets.hkdf(held.material, params.hash, params.salt, params.info, length);
      case "ecdh":
        return Subtle.truncated(this.curves.derive(held.material, params.peer.material), length);
      case "x25519":
        return Subtle.truncated(this.edwards.derive(held.material, params.peer.material), length);
    }
  }

  /** A key agreement's secret cut to `length` bits, or whole when `length` is null. */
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
    const name = Subtle.named(value);
    if (name === "hmac") return { kind: "hmac", ...Subtle.hmacParams(value) };
    const aes = AES_NAMES[name];
    if (aes !== undefined) return { kind: "aes", name: aes, length: Subtle.aesParams(value) };
    if (name === "aes-kw") return { kind: "aes-kw" };
    return unrecognized(name);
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
    if (derived.kind === "aes-kw") return this.unimplemented("deriveKey", "AES-KW");
    const length =
      derived.kind === "hmac"
        ? Secrets.hmacLength(derived.hash, derived.length, "derive")
        : Secrets.aesLength(derived.length);
    const secret = this.bits(params, held, length);
    const made =
      derived.kind === "hmac"
        ? this.secrets.importHmac("raw", secret, derived.hash, derived.length, extractable, usages)
        : this.secrets.importAes("raw", secret, derived.name, extractable, usages);
    Usages.useless(made.held.type, made.held.usages);
    return this.keyring.mint(made.held, made.shown);
  }
}
