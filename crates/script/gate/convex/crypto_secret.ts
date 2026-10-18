// Web Crypto's secret-key algorithms in Convex's runtime: HMAC, AES-CBC, AES-CTR, AES-GCM,
// PBKDF2 and HKDF, their keys' import and export, and the refusals each makes.
import { actionGeneric } from "convex/server";

import { bytes, hex } from "./crypto_keys.ts";
import { answer, each, query } from "./lib.ts";

const subtle = () => crypto.subtle;
const message = bytes("54686520717569636b2062726f776e20666f78");
const key16 = bytes("000102030405060708090a0b0c0d0e0f");
const key24 = bytes("000102030405060708090a0b0c0d0e0f1011121314151617");
const key32 = bytes("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
const iv16 = bytes("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
const iv12 = bytes("cafebabefacedbaddecaf888");
const hashes = ["SHA-1", "SHA-256", "SHA-384", "SHA-512"];

const hmacKey = (
  hash: string,
  usages: KeyUsage[] = ["sign", "verify"],
  raw: Uint8Array<ArrayBuffer> = key16,
) => subtle().importKey("raw", raw, { name: "HMAC", hash }, true, usages);

const aesKey = (
  name: string,
  raw: Uint8Array<ArrayBuffer> = key16,
  usages: KeyUsage[] = ["encrypt", "decrypt"],
) => subtle().importKey("raw", raw, name, true, usages);

export const hmacVectors = query(() =>
  each(
    hashes.map((hash) => async () => {
      const key = await hmacKey(hash);
      const signature = await subtle().sign("HMAC", key, message);
      const wrong = new Uint8Array(signature.slice(0));
      wrong[0] ^= 1;
      return [
        hex(signature),
        key.algorithm,
        await subtle().verify("HMAC", key, signature, message),
        await subtle().verify({ name: "hmac" }, key, wrong, message),
        await subtle().verify("HMAC", key, signature.slice(1), message),
        await subtle().verify("HMAC", key, new Uint8Array(), message),
      ];
    }),
  ),
);

export const hmacLengths = query(() =>
  each(
    [
      { hash: "SHA-256", length: 128 },
      { hash: "SHA-256", length: 121 },
      { hash: "SHA-256", length: 120 },
      { hash: "SHA-256", length: 136 },
      { hash: "SHA-256", length: 0 },
      { hash: "SHA-256", length: 8 },
      { hash: "SHA-512", length: -8 },
      { hash: "SHA-512", length: 1.5 },
      { hash: "SHA-512", length: "128" },
      { hash: "SHA-512", length: null },
      { hash: "SHA-512", length: 2 ** 32 + 128 },
    ].map((params) => async () => {
      const key = await subtle().importKey(
        "raw",
        key16,
        { name: "HMAC", ...params } as never,
        true,
        ["sign"],
      );
      return [key.algorithm, hex(await subtle().exportKey("raw", key))];
    }),
  ),
);

export const hmacImports = query(() =>
  each([
    () =>
      subtle().importKey("raw", new Uint8Array(), { name: "HMAC", hash: "SHA-1" }, true, ["sign"]),
    () =>
      subtle().importKey("raw", key16, { name: "HMAC", hash: "SHA-1" }, true, ["encrypt"] as never),
    () => subtle().importKey("raw", key16, { name: "HMAC", hash: "SHA-1" }, true, []),
    () => subtle().importKey("spki", key16, { name: "HMAC", hash: "SHA-1" }, true, ["sign"]),
    () => subtle().importKey("pkcs8", key16, { name: "HMAC", hash: "SHA-1" }, true, ["sign"]),
    async () =>
      (
        await subtle().importKey("raw", key16, { name: "HMAC", hash: "SHA-1" }, false, [
          "verify",
          "sign",
        ])
      ).usages,
  ]),
);

const jwkImport = (
  jwk: object,
  hash = "SHA-256",
  usages: KeyUsage[] = ["sign"],
  extractable = true,
) => subtle().importKey("jwk", jwk as JsonWebKey, { name: "HMAC", hash }, extractable, usages);

export const hmacJwk = query(() =>
  each([
    async () =>
      subtle().exportKey("jwk", await jwkImport({ kty: "oct", k: "AAECAwQFBgcICQoLDA0ODw" })),
    async () => (await jwkImport({ kty: "oct", k: "xxx", alg: "HS512" }, "SHA-512")).algorithm,
    async () => subtle().exportKey("jwk", await jwkImport({ kty: "oct", k: "xxx" }, "SHA-512")),
    async () =>
      subtle().exportKey(
        "jwk",
        await jwkImport({ kty: "oct", k: "a-_AlFa-2-OmEGa_-z==" }, "SHA-384"),
      ),
    async () =>
      subtle().exportKey("jwk", await jwkImport({ kty: "oct", k: "_____________________w==" })),
    () => jwkImport({ kty: "oct", k: "AAEC+/" }),
    () => jwkImport({ kty: "oct", k: "A" }),
    () => jwkImport({ kty: "oct", k: "AAECAw=" }),
    () => jwkImport({ kty: "oct", k: "AA=C" }),
    () => jwkImport({ kty: "oct", k: " AAEC" }),
    () => jwkImport({ kty: "oct", k: "" }),
    () => jwkImport({ kty: "oct" }),
    () => jwkImport({ kty: "EC", k: "AAEC" }),
    () => jwkImport({ k: "AAEC" }),
    () => jwkImport({ kty: "oct", k: "AAEC", alg: "HS1" }),
    () => jwkImport({ kty: "oct", k: "AAEC", alg: "HS256" }),
    () => jwkImport({ kty: "oct", k: "AAEC", use: "enc" }),
    () => jwkImport({ kty: "oct", k: "AAEC", use: "enc" }, "SHA-256", []),
    () => jwkImport({ kty: "oct", k: "AAEC", use: "sig" }),
    () => jwkImport({ kty: "oct", k: "AAEC", key_ops: ["verify"] }),
    () => jwkImport({ kty: "oct", k: "AAEC", key_ops: ["sign", "sign"] }),
    () => jwkImport({ kty: "oct", k: "AAEC", key_ops: ["sign", "bogus"] }),
    () => jwkImport({ kty: "oct", k: "AAEC", ext: false }),
    () => jwkImport({ kty: "oct", k: "AAEC", ext: false }, "SHA-256", ["sign"], false),
    () => jwkImport({ kty: "oct", k: "AAEC", ext: true, key_ops: [] }, "SHA-256", ["sign"]),
    async () => {
      const key = await jwkImport({ kty: "oct", k: "AAEC" }, "SHA-1", ["verify", "sign"]);
      return [await subtle().exportKey("jwk", key), hex(await subtle().sign("HMAC", key, message))];
    },
  ]),
);

export const exports = query(() =>
  each([
    async () =>
      subtle()
        .exportKey("raw", await hmacKey("SHA-256"))
        .then(hex),
    async () => subtle().exportKey("spki", await hmacKey("SHA-256")),
    async () => subtle().exportKey("pkcs8", await aesKey("AES-GCM")),
    async () =>
      subtle().exportKey(
        "raw",
        await subtle().importKey("raw", key16, { name: "HMAC", hash: "SHA-1" }, false, ["sign"]),
      ),
    async () => subtle().exportKey("jwk", await aesKey("AES-CBC")),
    async () => subtle().exportKey("jwk", await aesKey("AES-CTR", key24)),
    async () => subtle().exportKey("jwk", await aesKey("AES-GCM", key32, ["decrypt"])),
    async () =>
      subtle()
        .exportKey("raw", await aesKey("AES-GCM", key32))
        .then(hex),
  ]),
);

export const aesImports = query(() =>
  each([
    async () => (await aesKey("AES-CBC")).algorithm,
    async () => (await aesKey("aes-ctr", key24)).algorithm,
    async () =>
      (await subtle().importKey("raw", key32, { name: "AES-GCM", length: 128 }, true, ["encrypt"]))
        .algorithm,
    () => aesKey("AES-GCM", new Uint8Array(20)),
    () => aesKey("AES-GCM", new Uint8Array(0)),
    () => aesKey("AES-GCM", key16, ["sign"]),
    () => aesKey("AES-GCM", key16, ["wrapKey"]),
    () => aesKey("AES-GCM", key16, []),
    () => subtle().importKey("spki", key16, "AES-GCM", true, ["encrypt"]),
    async () =>
      (
        await subtle().importKey(
          "jwk",
          { kty: "oct", k: "AAECAwQFBgcICQoLDA0ODw", alg: "A128GCM" },
          "AES-GCM",
          true,
          ["encrypt"],
        )
      ).algorithm,
    () =>
      subtle().importKey(
        "jwk",
        { kty: "oct", k: "AAECAwQFBgcICQoLDA0ODw", alg: "A256GCM" },
        "AES-GCM",
        true,
        ["encrypt"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { kty: "oct", k: "AAECAwQFBgcICQoLDA0ODw", alg: "A128CBC" },
        "AES-GCM",
        true,
        ["encrypt"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { kty: "oct", k: "AAECAwQFBgcICQoLDA0ODw", use: "sig" },
        "AES-GCM",
        true,
        ["encrypt"],
      ),
    () =>
      subtle().importKey("jwk", { kty: "oct", k: "AAECAwQFBgcICQoLDA0" }, "AES-GCM", true, [
        "encrypt",
      ]),
  ]),
);

const cbc = async (raw: Uint8Array<ArrayBuffer>) => {
  const key = await aesKey("AES-CBC", raw);
  const sealed = await subtle().encrypt({ name: "AES-CBC", iv: iv16 }, key, message);
  const empty = await subtle().encrypt({ name: "AES-CBC", iv: iv16 }, key, new Uint8Array());
  return [
    hex(sealed),
    hex(empty),
    hex(await subtle().decrypt({ name: "AES-CBC", iv: iv16 }, key, sealed)),
    hex(await subtle().decrypt({ name: "AES-CBC", iv: iv16 }, key, empty)),
  ];
};

export const aesCbc = query(() =>
  each([
    () => cbc(key16),
    () => cbc(key24),
    () => cbc(key32),
    async () => subtle().encrypt({ name: "AES-CBC", iv: iv12 }, await aesKey("AES-CBC"), message),
    async () => subtle().decrypt({ name: "AES-CBC", iv: iv16 }, await aesKey("AES-CBC"), message),
    async () =>
      subtle().decrypt({ name: "AES-CBC", iv: iv16 }, await aesKey("AES-CBC"), new Uint8Array(16)),
    async () =>
      subtle().decrypt({ name: "AES-CBC", iv: iv16 }, await aesKey("AES-CBC"), new Uint8Array()),
    async () => subtle().encrypt({ name: "AES-CBC" } as never, await aesKey("AES-CBC"), message),
    async () =>
      subtle().encrypt({ name: "AES-CBC", iv: "x" } as never, await aesKey("AES-CBC"), message),
    async () => subtle().encrypt({ name: "AES-CBC", iv: iv16 }, await aesKey("AES-GCM"), message),
    async () =>
      subtle().encrypt(
        { name: "AES-CBC", iv: iv16 },
        await aesKey("AES-CBC", key16, ["decrypt"]),
        message,
      ),
    async () =>
      subtle().decrypt(
        { name: "AES-CBC", iv: iv16 },
        await aesKey("AES-CBC", key16, ["encrypt"]),
        message,
      ),
  ]),
);

export const aesCtr = query(() =>
  each([
    ...[1, 2, 3, 4, 8, 32, 64, 127, 128].map((length) => async () => {
      const key = await aesKey("AES-CTR");
      const counter = new Uint8Array(16).fill(0xff);
      const sealed = await subtle().encrypt(
        { name: "AES-CTR", counter, length },
        key,
        new Uint8Array(40),
      );
      const opened = await subtle().decrypt({ name: "AES-CTR", counter, length }, key, sealed);
      return [length, hex(sealed), hex(opened)];
    }),
    async () => {
      const key = await aesKey("AES-CTR", key32);
      const counter = bytes("000102030405060708090a0b0c0dfffe");
      return hex(
        await subtle().encrypt({ name: "AES-CTR", counter, length: 16 }, key, new Uint8Array(70)),
      );
    },
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv16, length: 0 },
        await aesKey("AES-CTR"),
        message,
      ),
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv16, length: 129 },
        await aesKey("AES-CTR"),
        message,
      ),
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv16, length: 256 },
        await aesKey("AES-CTR"),
        message,
      ),
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv16, length: -1 },
        await aesKey("AES-CTR"),
        message,
      ),
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv16, length: 1 },
        await aesKey("AES-CTR"),
        new Uint8Array(33),
      ),
    async () =>
      subtle()
        .encrypt(
          { name: "AES-CTR", counter: iv16, length: 1 },
          await aesKey("AES-CTR"),
          new Uint8Array(32),
        )
        .then(hex),
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv12, length: 64 },
        await aesKey("AES-CTR"),
        message,
      ),
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv16 } as never,
        await aesKey("AES-CTR"),
        message,
      ),
    async () =>
      subtle().encrypt(
        { name: "AES-CTR", counter: iv16, length: 64 },
        await aesKey("AES-CBC"),
        message,
      ),
  ]),
);

const gcm =
  (params: object, raw: Uint8Array<ArrayBuffer> = key16, data: Uint8Array<ArrayBuffer> = message) =>
  async () => {
    const key = await aesKey("AES-GCM", raw);
    const algorithm = { name: "AES-GCM", ...params } as AesGcmParams;
    const sealed = await subtle().encrypt(algorithm, key, data);
    return [hex(sealed), hex(await subtle().decrypt(algorithm, key, sealed))];
  };

export const aesGcm = query(() =>
  each([
    gcm({ iv: iv12 }),
    gcm({ iv: iv12 }, key24),
    gcm({ iv: iv12 }, key32),
    gcm({ iv: iv12, additionalData: bytes("feedfacedeadbeef") }),
    gcm({ iv: iv12, additionalData: new Uint8Array() }),
    gcm({ iv: iv12, tagLength: 128 }),
    gcm({ iv: iv12 }, key16, new Uint8Array()),
    gcm({ iv: iv16 }),
    gcm({ iv: bytes("cafebabefacedbad") }),
    gcm({ iv: bytes("01") }),
    gcm({ iv: new Uint8Array(64).fill(3) }),
    gcm({ iv: new Uint8Array() }),
    gcm({ iv: iv12, tagLength: 96 }),
    gcm({ iv: iv12, tagLength: 120 }),
    gcm({ iv: iv12, tagLength: 104 }),
    gcm({ iv: iv12, tagLength: 64 }),
    gcm({ iv: iv12, tagLength: 32 }),
    gcm({ iv: iv12, tagLength: 100 }),
    gcm({ iv: iv12, tagLength: 0 }),
    gcm({ iv: iv12, tagLength: 136 }),
    gcm({ iv: iv12, tagLength: 384 }),
    gcm({}),
    async () => {
      const key = await aesKey("AES-GCM");
      const sealed = new Uint8Array(
        await subtle().encrypt({ name: "AES-GCM", iv: iv12 }, key, message),
      );
      sealed[0] ^= 1;
      return subtle().decrypt({ name: "AES-GCM", iv: iv12 }, key, sealed);
    },
    async () =>
      subtle().decrypt({ name: "AES-GCM", iv: iv12 }, await aesKey("AES-GCM"), new Uint8Array(15)),
    async () =>
      subtle().decrypt(
        { name: "AES-GCM", iv: iv12, tagLength: 96 },
        await aesKey("AES-GCM"),
        new Uint8Array(11),
      ),
    async () =>
      subtle().decrypt({ name: "AES-GCM", iv: iv12 }, await aesKey("AES-GCM"), new Uint8Array(16)),
    async () => {
      const key = await aesKey("AES-GCM");
      const sealed = await subtle().encrypt(
        { name: "AES-GCM", iv: iv12, additionalData: message },
        key,
        message,
      );
      return subtle().decrypt({ name: "AES-GCM", iv: iv12 }, key, sealed);
    },
  ]),
);

const pbkdf2Key = (usages: KeyUsage[] = ["deriveBits", "deriveKey"]) =>
  subtle().importKey("raw", bytes("70617373776f7264"), "PBKDF2", false, usages);

const salt = bytes("73616c74");

export const pbkdf2 = query(() =>
  each([
    ...hashes.map(
      (hash) => async () =>
        hex(
          await subtle().deriveBits(
            { name: "PBKDF2", hash, salt, iterations: 2 },
            await pbkdf2Key(),
            160,
          ),
        ),
    ),
    async () => {
      const key = await pbkdf2Key();
      return [key.type, key.extractable, key.algorithm, key.usages];
    },
    async () =>
      hex(
        await subtle().deriveBits(
          { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
          await pbkdf2Key(),
          0,
        ),
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 0 },
        await pbkdf2Key(),
        128,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await pbkdf2Key(),
        12,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await pbkdf2Key(),
        null as never,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await pbkdf2Key(),
        undefined as never,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await pbkdf2Key(),
        524296,
      ),
    async () =>
      (
        await subtle().deriveBits(
          { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
          await pbkdf2Key(),
          524288,
        )
      ).byteLength,
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await pbkdf2Key(),
        -8,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await pbkdf2Key(),
        "64" as never,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt } as never,
        await pbkdf2Key(),
        64,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", iterations: 1 } as never,
        await pbkdf2Key(),
        64,
      ),
    async () =>
      subtle().deriveBits({ name: "PBKDF2", salt, iterations: 1 } as never, await pbkdf2Key(), 64),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await pbkdf2Key(["deriveKey"]),
        64,
      ),
    async () =>
      subtle().deriveBits(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 1 },
        await hkdfKey(),
        64,
      ),
    () => subtle().importKey("raw", salt, "PBKDF2", true, ["deriveBits"]),
    () => subtle().importKey("raw", salt, "PBKDF2", false, ["sign"]),
    () => subtle().importKey("jwk", { kty: "oct", k: "AAEC" }, "PBKDF2", false, ["deriveBits"]),
    async () => subtle().exportKey("raw", await pbkdf2Key()),
  ]),
);

const hkdfKey = (usages: KeyUsage[] = ["deriveBits", "deriveKey"]) =>
  subtle().importKey("raw", new Uint8Array(22).fill(0x0b), "HKDF", false, usages);

const hkdfParams = (hash = "SHA-256") => ({
  name: "HKDF",
  hash,
  salt: bytes("000102030405060708090a0b0c"),
  info: bytes("f0f1f2f3f4f5f6f7f8f9"),
});

export const hkdf = query(() =>
  each([
    ...hashes.map(
      (hash) => async () => hex(await subtle().deriveBits(hkdfParams(hash), await hkdfKey(), 336)),
    ),
    async () => {
      const key = await hkdfKey();
      return [key.type, key.extractable, key.algorithm, key.usages];
    },
    async () =>
      hex(
        await subtle().deriveBits(
          { ...hkdfParams(), salt: new Uint8Array(), info: new Uint8Array() },
          await hkdfKey(),
          256,
        ),
      ),
    async () => hex(await subtle().deriveBits(hkdfParams(), await hkdfKey(), 0)),
    async () => subtle().deriveBits(hkdfParams(), await hkdfKey(), 7),
    async () => subtle().deriveBits(hkdfParams(), await hkdfKey(), null as never),
    async () => (await subtle().deriveBits(hkdfParams(), await hkdfKey(), 255 * 256)).byteLength,
    async () => subtle().deriveBits(hkdfParams(), await hkdfKey(), 255 * 256 + 8),
    async () =>
      (await subtle().deriveBits(hkdfParams("SHA-1"), await hkdfKey(), 255 * 160)).byteLength,
    async () => subtle().deriveBits(hkdfParams("SHA-1"), await hkdfKey(), 255 * 160 + 8),
    async () =>
      subtle().deriveBits({ name: "HKDF", hash: "SHA-256", salt } as never, await hkdfKey(), 64),
    async () =>
      subtle().deriveBits(
        { name: "HKDF", hash: "SHA-256", info: salt } as never,
        await hkdfKey(),
        64,
      ),
    async () => subtle().deriveBits(hkdfParams(), await pbkdf2Key(), 64),
    () => subtle().importKey("raw", salt, "HKDF", true, ["deriveBits"]),
    () => subtle().importKey("pkcs8", salt, "HKDF", false, ["deriveBits"]),
    () => subtle().importKey("raw", salt, "HKDF", false, ["encrypt"]),
    async () => subtle().exportKey("raw", await hkdfKey()),
  ]),
);

export const deriveKeys = query(() =>
  each([
    async () => {
      const key = await subtle().deriveKey(
        hkdfParams(),
        await hkdfKey(),
        { name: "AES-GCM", length: 128 },
        true,
        ["encrypt"],
      );
      return [key.algorithm, key.usages, key.type, hex(await subtle().exportKey("raw", key))];
    },
    async () => {
      const key = await subtle().deriveKey(
        hkdfParams(),
        await hkdfKey(),
        { name: "HMAC", hash: "SHA-384" },
        false,
        ["sign"],
      );
      return [key.algorithm, key.usages, key.extractable];
    },
    async () => {
      const key = await subtle().deriveKey(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 3 },
        await pbkdf2Key(),
        { name: "HMAC", hash: "SHA-1", length: 64 },
        true,
        ["verify"],
      );
      return [key.algorithm, hex(await subtle().exportKey("raw", key))];
    },
    async () => {
      const key = await subtle().deriveKey(
        { name: "PBKDF2", hash: "SHA-256", salt, iterations: 3 },
        await pbkdf2Key(),
        { name: "AES-CBC", length: 256 },
        true,
        ["decrypt"],
      );
      return hex(await subtle().exportKey("raw", key));
    },
    async () =>
      subtle().deriveKey(hkdfParams(), await hkdfKey(), { name: "AES-GCM", length: 100 }, true, [
        "encrypt",
      ]),
    async () =>
      subtle().deriveKey(hkdfParams(), await hkdfKey(), { name: "AES-GCM" } as never, true, [
        "encrypt",
      ]),
    async () =>
      subtle().deriveKey(hkdfParams(), await hkdfKey(), { name: "AES-GCM", length: 128 }, true, []),
    async () =>
      subtle().deriveKey(hkdfParams(), await hkdfKey(), { name: "AES-GCM", length: 128 }, true, [
        "sign",
      ]),
    async () =>
      subtle().deriveKey(
        hkdfParams(),
        await hkdfKey(),
        { name: "HMAC", hash: "SHA-1", length: 12 },
        true,
        ["sign"],
      ),
    async () =>
      subtle().deriveKey(
        hkdfParams(),
        await hkdfKey(),
        { name: "HMAC", hash: "SHA-1", length: 0 },
        true,
        ["sign"],
      ),
    async () => subtle().deriveKey(hkdfParams(), await hkdfKey(), "HKDF", false, ["deriveBits"]),
    async () =>
      subtle().deriveKey(
        hkdfParams(),
        await hkdfKey(["deriveBits"]),
        { name: "AES-GCM", length: 128 },
        true,
        ["encrypt"],
      ),
    async () =>
      subtle().deriveKey(hkdfParams(), await hkdfKey(), { name: "aes-gcm", length: 128 }, true, [
        "encrypt",
      ]),
  ]),
);

export const deriveKeyWrapping = query(() =>
  hkdfKey().then((key) =>
    subtle().deriveKey(hkdfParams(), key, { name: "AES-KW", length: 128 }, true, ["wrapKey"]),
  ),
);

export const aesKwImport = query(() =>
  subtle().importKey("raw", key16, "AES-KW", true, ["wrapKey"]),
);

const generated = async (): Promise<string> => {
  const out: unknown[] = [];
  for (const [algorithm, usages] of [
    [{ name: "HMAC", hash: "SHA-256" }, ["sign", "verify"]],
    [{ name: "HMAC", hash: "SHA-512" }, ["sign"]],
    [{ name: "HMAC", hash: "SHA-1", length: 80 }, ["verify"]],
    [{ name: "HMAC", hash: "SHA-1", length: 81 }, ["verify"]],
    [{ name: "HMAC", hash: "SHA-1", length: 0 }, ["verify"]],
    [{ name: "HMAC", hash: "SHA-1" }, ["encrypt"]],
    [{ name: "HMAC", hash: "SHA-1" }, []],
    [{ name: "AES-GCM", length: 256 }, ["encrypt", "decrypt"]],
    [{ name: "AES-CBC", length: 192 }, ["wrapKey"]],
    [{ name: "AES-CTR", length: 128 }, ["unwrapKey", "encrypt"]],
    [{ name: "AES-CTR", length: 100 }, ["encrypt"]],
    [{ name: "AES-CTR" }, ["encrypt"]],
    [{ name: "aes-ctr", length: 128 }, ["encrypt"]],
    [{ name: "AES-GCM", length: 128 }, ["sign"]],
    [{ name: "AES-GCM", length: 128 }, []],
  ] as const) {
    try {
      const key = await subtle().generateKey(algorithm as never, true, usages as never);
      if ("privateKey" in key) throw new TypeError("a pair");
      out.push([key, (await subtle().exportKey("raw", key)).byteLength]);
    } catch (error) {
      out.push(error instanceof Error ? `threw ${error.name}: ${error.message}` : String(error));
    }
  }
  return answer(out);
};

export const generateSecret = actionGeneric({ args: {}, handler: generated });

export const generateWrapping = actionGeneric({
  args: {},
  handler: async () =>
    answer(await subtle().generateKey({ name: "AES-KW", length: 128 }, true, ["wrapKey"])),
});
