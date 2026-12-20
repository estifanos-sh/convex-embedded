// docs/spec/runtime/engine.yaml, Crypto; docs/spec/runtime/engine.yaml, Gate
import { hex } from "./crypto_keys.ts";
import { action, each, query } from "./lib.ts";

type Jwk = { pub?: string; alg?: string; ext?: boolean; key_ops?: string[] };
type Subtle = {
  importKey(...args: unknown[]): Promise<CryptoKey>;
  exportKey(format: "jwk", key: unknown): Promise<Jwk>;
  exportKey(format: string, key: unknown): Promise<ArrayBuffer>;
  generateKey(...args: unknown[]): Promise<CryptoKeyPair>;
  sign(...args: unknown[]): Promise<ArrayBuffer>;
  verify(...args: unknown[]): Promise<boolean>;
  digest(...args: unknown[]): Promise<ArrayBuffer>;
  encapsulateBits(...args: unknown[]): Promise<{ ciphertext: ArrayBuffer; sharedKey: ArrayBuffer }>;
  encapsulateKey(...args: unknown[]): Promise<{ ciphertext: ArrayBuffer; sharedKey: CryptoKey }>;
  decapsulateBits(...args: unknown[]): Promise<ArrayBuffer>;
  decapsulateKey(...args: unknown[]): Promise<CryptoKey>;
};

const subtle = () => crypto.subtle as unknown as Subtle;

const SIGNERS = ["ML-DSA-44", "ML-DSA-65", "ML-DSA-87"];
const KEMS = ["ML-KEM-512", "ML-KEM-768", "ML-KEM-1024"];
const HYBRIDS = ["MLKEM768-P256", "MLKEM768-X25519", "MLKEM1024-P384"];
const CIPHERTEXTS: Record<string, number> = {
  "ML-KEM-512": 768,
  "ML-KEM-768": 1088,
  "ML-KEM-1024": 1568,
  "MLKEM768-P256": 1088,
  "MLKEM768-X25519": 1088,
  "MLKEM1024-P384": 1568,
};
const ENCAPSULATION_KEYS: Record<string, number> = {
  "MLKEM768-P256": 1184,
  "MLKEM768-X25519": 1184,
  "MLKEM1024-P384": 1568,
};

const pattern = (length: number, step: number): Uint8Array<ArrayBuffer> =>
  Uint8Array.from({ length }, (_, at) => (at * step + 1) & 255);

const sum = async (buffer: ArrayBuffer | ArrayBufferView): Promise<string> =>
  hex(await subtle().digest("SHA-256", buffer)).slice(0, 16);

const shape = (key: CryptoKey) => [key.type, key.extractable, key.algorithm, key.usages];

const seedOf = (name: string) => pattern(name.startsWith("ML-KEM") ? 64 : 32, name.length + 3);

const privateUsages = (name: string): string[] =>
  name.startsWith("ML-DSA") ? ["sign"] : ["decapsulateBits", "decapsulateKey"];

const publicUsages = (name: string): string[] =>
  name.startsWith("ML-DSA") ? ["verify"] : ["encapsulateBits"];

const seeded = (name: string, extractable = true) =>
  subtle().importKey("raw-seed", seedOf(name), { name }, extractable, privateUsages(name));

const exported = async (name: string) => {
  const key = await seeded(name);
  const jwk = await subtle().exportKey("jwk", key);
  const pub = await subtle().exportKey(
    "raw-public",
    await subtle().importKey(
      "jwk",
      { kty: "AKP", alg: name, pub: jwk.pub },
      { name },
      true,
      publicUsages(name),
    ),
  );
  return { key, jwk, pub: new Uint8Array(pub) };
};

const keys = (name: string) =>
  each([
    async () => shape(await seeded(name)),
    async () => {
      const { jwk, pub } = await exported(name);
      return [Object.keys(jwk), jwk.alg, jwk.ext, jwk.key_ops, pub.length, await sum(pub)];
    },
    async () => hex(await subtle().exportKey("raw-seed", await seeded(name))),
    async () => sum(await subtle().exportKey("pkcs8", await seeded(name))),
    async () => {
      const { pub } = await exported(name);
      const key = await subtle().importKey("raw-public", pub, { name }, true, publicUsages(name));
      return [shape(key), await sum(await subtle().exportKey("spki", key))];
    },
    async () => {
      const pkcs8 = await subtle().exportKey("pkcs8", await seeded(name));
      const key = await subtle().importKey("pkcs8", pkcs8, { name }, true, privateUsages(name));
      return hex(await subtle().exportKey("raw-seed", key));
    },
    async () => {
      const { pub } = await exported(name);
      const spki = await subtle().exportKey(
        "spki",
        await subtle().importKey("raw-public", pub, { name }, true, []),
      );
      const key = await subtle().importKey("spki", spki, { name }, true, publicUsages(name));
      return sum(await subtle().exportKey("raw-public", key));
    },
    async () => subtle().exportKey("raw", await seeded(name)),
    async () => subtle().exportKey("spki", await seeded(name)),
    async () => subtle().exportKey("raw-public", await seeded(name)),
    async () => subtle().exportKey("raw-seed", (await exported(name)).key),
    async () => subtle().exportKey("jwk", await seeded(name, false)),
    async () => subtle().importKey("raw", seedOf(name), { name }, true, privateUsages(name)),
    async () => subtle().importKey("raw-seed", pattern(31, 1), { name }, true, privateUsages(name)),
    async () => subtle().importKey("raw-seed", seedOf(name), { name }, true, publicUsages(name)),
    async () => subtle().importKey("raw-public", pattern(40, 1), { name }, true, []),
    async () => subtle().importKey("spki", pattern(40, 1), { name }, true, []),
    async () => subtle().importKey("pkcs8", pattern(40, 1), { name }, true, privateUsages(name)),
    async () => {
      const { jwk } = await exported(name);
      return subtle().importKey("jwk", { ...jwk, alg: "ML-DSA-44" }, { name }, true, []);
    },
    async () => {
      const { jwk } = await exported(name);
      return subtle().importKey("jwk", { ...jwk, kty: "OKP" }, { name }, true, []);
    },
    async () => {
      const { jwk } = await exported(name);
      const other = await subtle().exportKey(
        "jwk",
        await seeded(name === "ML-KEM-768" ? "ML-KEM-512" : "ML-KEM-768"),
      );
      return subtle().importKey(
        "jwk",
        { ...jwk, pub: other.pub },
        { name },
        true,
        privateUsages(name),
      );
    },
    async () => {
      const { jwk } = await exported(name);
      return shape(await subtle().importKey("jwk", jwk, { name }, false, privateUsages(name)));
    },
  ]);

export const latticeKeys = query(async () => ({
  signers: await Promise.all(SIGNERS.map(keys)),
  kems: await Promise.all(KEMS.map(keys)),
  hybrids: await Promise.all(HYBRIDS.map(keys)),
}));

const ciphertextOf = async (name: string): Promise<Uint8Array<ArrayBuffer>> => {
  const body = pattern(CIPHERTEXTS[name] ?? 0, 7);
  const encapsulation = ENCAPSULATION_KEYS[name];
  if (encapsulation === undefined) return body;
  const { pub } = await exported(name);
  const sent = pub.slice(encapsulation);
  const out = new Uint8Array(body.length + sent.length);
  out.set(body);
  out.set(sent, body.length);
  return out;
};

const decapsulations = (name: string) =>
  each([
    async () =>
      sum(await subtle().decapsulateBits({ name }, await seeded(name), await ciphertextOf(name))),
    async () => {
      const key = await subtle().decapsulateKey(
        { name },
        await seeded(name),
        await ciphertextOf(name),
        { name: "HMAC", hash: "SHA-256" },
        true,
        ["sign"],
      );
      return [shape(key), await sum(await subtle().exportKey("raw", key))];
    },
    async () =>
      shape(
        await subtle().decapsulateKey(
          name,
          await seeded(name),
          await ciphertextOf(name),
          "AES-GCM",
          false,
          ["encrypt"],
        ),
      ),
    async () =>
      subtle().decapsulateKey(
        { name },
        await seeded(name),
        await ciphertextOf(name),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    async () => subtle().decapsulateBits({ name }, await seeded(name), pattern(17, 1)),
    async () => {
      const ciphertext = await ciphertextOf(name);
      ciphertext[CIPHERTEXTS[name] ?? 0] = 5;
      return subtle().decapsulateBits({ name }, await seeded(name), ciphertext);
    },
    async () =>
      subtle().decapsulateBits(
        { name: name === "ML-KEM-512" ? "ML-KEM-768" : "ML-KEM-512" },
        await seeded(name),
        await ciphertextOf(name),
      ),
    async () =>
      subtle().decapsulateBits(
        { name },
        await subtle().importKey("raw-seed", seedOf(name), { name }, true, ["decapsulateKey"]),
        await ciphertextOf(name),
      ),
    async () => subtle().encapsulateBits({ name }, (await exported(name)).key),
    async () => {
      const { pub } = await exported(name);
      return subtle().encapsulateBits(
        { name },
        await subtle().importKey("raw-public", pub, { name }, true, ["encapsulateBits"]),
      );
    },
  ]);

export const latticeDecapsulations = query(async () => ({
  kems: await Promise.all(KEMS.map(decapsulations)),
  hybrids: await Promise.all(HYBRIDS.map(decapsulations)),
}));

const verifications = (name: string) =>
  each([
    async () => {
      const { pub } = await exported(name);
      const key = await subtle().importKey("raw-public", pub, { name }, true, ["verify"]);
      return subtle().verify({ name }, key, pattern(64, 1), pattern(5, 1));
    },
    async () => {
      const { pub } = await exported(name);
      const key = await subtle().importKey("raw-public", pub, { name }, true, ["verify"]);
      return subtle().verify(
        { name, context: pattern(256, 1) },
        key,
        pattern(64, 1),
        pattern(5, 1),
      );
    },
    async () => subtle().sign({ name }, await seeded(name), pattern(5, 1)),
    async () => subtle().sign({ name: "Ed25519" }, await seeded(name), pattern(5, 1)),
    async () => subtle().generateKey({ name }, true, ["sign", "verify"]),
  ]);

export const latticeVerifications = query(async () => Promise.all(SIGNERS.map(verifications)));

export const latticeArguments = query(() =>
  each([
    () => subtle().encapsulateBits(),
    () => subtle().encapsulateKey({ name: "ML-KEM-768" }),
    () => subtle().decapsulateBits({ name: "ML-KEM-768" }, null),
    () => subtle().decapsulateKey({ name: "ML-KEM-768" }, null, null, null, true),
    () => subtle().encapsulateBits({ name: "ML-DSA-44" }, null),
    () => subtle().encapsulateBits({ name: "X25519" }, null),
    () => subtle().decapsulateBits("ml-kem-768", null, new Uint8Array(1)),
    () => subtle().importKey("raw-public", new Uint8Array(32), { name: "Ed25519" }, true, []),
    () =>
      subtle().importKey("raw-seed", new Uint8Array(32), { name: "HMAC", hash: "SHA-256" }, true, [
        "sign",
      ]),
    () =>
      subtle().importKey("raw-seed", new Uint8Array(32), { name: "HKDF" }, false, ["deriveBits"]),
    () =>
      subtle().importKey(
        "raw-public",
        new Uint8Array(32),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        [],
      ),
    () =>
      subtle().importKey("raw-public", new Uint8Array(32), "MLKEM768-X25519", true, [
        "decapsulateBits",
      ]),
    () => subtle().importKey("jwk", new Uint8Array(32), "ML-KEM-768", true, []),
    async () =>
      subtle().exportKey(
        "raw-seed",
        await subtle().importKey("raw", new Uint8Array(16), "AES-GCM", true, ["encrypt"]),
      ),
  ]),
);

const roundTrip = async (name: string) => {
  if (name.startsWith("ML-DSA")) {
    const pair = await subtle().generateKey({ name }, true, ["sign", "verify"]);
    const signature = await subtle().sign(
      { name, context: pattern(3, 1) },
      pair.privateKey,
      pattern(5, 1),
    );
    return [
      shape(pair.privateKey),
      shape(pair.publicKey),
      signature.byteLength,
      await subtle().verify(
        { name, context: pattern(3, 1) },
        pair.publicKey,
        signature,
        pattern(5, 1),
      ),
      await subtle().verify({ name }, pair.publicKey, signature, pattern(5, 1)),
    ];
  }
  const pair = await subtle().generateKey({ name }, true, [
    "encapsulateBits",
    "encapsulateKey",
    "decapsulateBits",
    "decapsulateKey",
  ]);
  const bits = await subtle().encapsulateBits({ name }, pair.publicKey);
  const opened = await subtle().decapsulateBits({ name }, pair.privateKey, bits.ciphertext);
  const sealed = await subtle().encapsulateKey({ name }, pair.publicKey, "AES-GCM", true, [
    "encrypt",
  ]);
  const unsealed = await subtle().decapsulateKey(
    { name },
    pair.privateKey,
    sealed.ciphertext,
    "AES-GCM",
    true,
    ["encrypt"],
  );
  return [
    shape(pair.privateKey),
    shape(pair.publicKey),
    Object.keys(bits),
    bits.ciphertext.byteLength,
    bits.sharedKey.byteLength,
    hex(bits.sharedKey) === hex(opened),
    shape(sealed.sharedKey),
    hex(await subtle().exportKey("raw", sealed.sharedKey)) ===
      hex(await subtle().exportKey("raw", unsealed)),
  ];
};

export const latticesRoundTrip = action(() =>
  each([...SIGNERS, ...KEMS, ...HYBRIDS].map((name) => () => roundTrip(name))),
);
