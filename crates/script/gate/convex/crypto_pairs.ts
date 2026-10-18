// Web Crypto's key pairs in Convex's runtime: RSASSA-PKCS1-v1_5, RSA-PSS, RSA-OAEP, ECDSA and ECDH
// on P-256, P-384 and P-521, Ed25519 and X25519; their import and export in every format, what a
// query may compute with them (no fresh randomness), and what an action computes.
import { actionGeneric } from "convex/server";

import { bytes, hex, keys } from "./crypto_keys.ts";
import { answer, each, query } from "./lib.ts";

const subtle = () => crypto.subtle;
const data = bytes("0102030405");
const hashes = ["SHA-1", "SHA-256", "SHA-384", "SHA-512"];
const curves = ["P-256", "P-384", "P-521"] as const;

const jwk = (fields: object, without: string[] = []): JsonWebKey =>
  Object.fromEntries(Object.entries(fields).filter(([name]) => !without.includes(name)));

const shape = (key: CryptoKey) => [key.type, key.extractable, key.algorithm, key.usages];

const rsaPrivate = (
  name: string,
  hash = "SHA-256",
  usages: KeyUsage[] = name === "RSA-OAEP" ? ["decrypt"] : ["sign"],
) => subtle().importKey("pkcs8", bytes(keys.rsa.pkcs8), { name, hash }, true, usages);

const rsaPublic = (
  name: string,
  hash = "SHA-256",
  usages: KeyUsage[] = name === "RSA-OAEP" ? ["encrypt"] : ["verify"],
) => subtle().importKey("spki", bytes(keys.rsa.spki), { name, hash }, true, usages);

export const rsaImports = query(() =>
  each([
    async () => shape(await rsaPrivate("RSASSA-PKCS1-v1_5")),
    async () => shape(await rsaPublic("RSA-PSS", "SHA-384")),
    async () => shape(await rsaPrivate("RSA-OAEP", "SHA-1")),
    async () =>
      shape(
        await subtle().importKey(
          "spki",
          bytes(keys.rsa1024.spki),
          { name: "RSA-OAEP", hash: "SHA-512" },
          false,
          [],
        ),
      ),
    async () =>
      shape(
        await subtle().importKey(
          "jwk",
          jwk(keys.rsa.jwk),
          { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
          true,
          ["sign"],
        ),
      ),
    async () =>
      shape(
        await subtle().importKey(
          "jwk",
          jwk(keys.rsa.jwk, ["d", "p", "q", "dp", "dq", "qi", "key_ops"]),
          { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
          true,
          ["verify"],
        ),
      ),
    async () =>
      shape(
        await subtle().importKey(
          "jwk",
          jwk(keys.rsa.jwk, ["p", "q", "dp", "dq", "qi"]),
          { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
          true,
          ["sign"],
        ),
      ),
    async () =>
      shape(
        await subtle().importKey(
          "jwk",
          jwk(keys.rsa.jwk, ["dp", "dq", "qi"]),
          { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
          true,
          ["sign"],
        ),
      ),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys.rsa.jwk, ["q"]),
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys.rsa.jwk, ["qi"]),
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys.rsa.jwk), oth: [] },
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys.rsa.jwk), d: "AQAB" },
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys.rsa.jwk), p: "AQAB" },
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys.rsa.jwk, ["n"]),
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey("jwk", jwk(keys.rsa.jwk), { name: "RSA-PSS", hash: "SHA-256" }, true, [
        "sign",
      ]),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys.rsa.jwk),
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-1" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys.rsa.jwk),
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["verify"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys.rsa.jwk), kty: "EC" },
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys.rsa.spki),
        { name: "RSA-PSS", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "spki",
        bytes(keys.rsa.pkcs8),
        { name: "RSA-PSS", hash: "SHA-256" },
        true,
        ["verify"],
      ),
    () =>
      subtle().importKey(
        "spki",
        bytes(keys["P-256"].spki),
        { name: "RSA-PSS", hash: "SHA-256" },
        true,
        ["verify"],
      ),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys["P-256"].pkcs8),
        { name: "RSA-PSS", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey("raw", bytes(keys.rsa.spki), { name: "RSA-PSS", hash: "SHA-256" }, true, [
        "verify",
      ]),
    () => rsaPrivate("RSA-PSS", "SHA-256", ["verify"]),
    () => rsaPublic("RSA-PSS", "SHA-256", ["sign"]),
    () => rsaPrivate("RSA-OAEP", "SHA-256", ["encrypt"]),
    () => rsaPrivate("RSA-OAEP", "SHA-256", ["unwrapKey"]).then(shape),
    () => rsaPrivate("RSA-OAEP", "SHA-256", []),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys.rsa.pkcs8),
        { name: "rsa-pss", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey("pkcs8", bytes(keys.rsa.pkcs8), { name: "RSA-PSS" } as never, true, [
        "sign",
      ]),
  ]),
);

export const rsaExports = query(() =>
  each([
    async () =>
      hex(await subtle().exportKey("pkcs8", await rsaPrivate("RSA-PSS"))) === keys.rsa.pkcs8,
    async () => hex(await subtle().exportKey("spki", await rsaPublic("RSA-PSS"))) === keys.rsa.spki,
    async () => subtle().exportKey("jwk", await rsaPrivate("RSA-PSS", "SHA-512")),
    async () => subtle().exportKey("jwk", await rsaPublic("RSA-OAEP", "SHA-384")),
    async () => subtle().exportKey("jwk", await rsaPublic("RSA-OAEP", "SHA-1")),
    async () => subtle().exportKey("jwk", await rsaPrivate("RSASSA-PKCS1-v1_5", "SHA-1")),
    async () => {
      const key = await subtle().importKey(
        "jwk",
        jwk(keys.rsa.jwk, ["p", "q", "dp", "dq", "qi"]),
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
        true,
        ["sign"],
      );
      return [
        Object.keys(await subtle().exportKey("jwk", key)),
        hex(await subtle().sign("RSASSA-PKCS1-v1_5", key, data)),
      ];
    },
    async () =>
      hex(
        await subtle().exportKey(
          "spki",
          await subtle().importKey(
            "jwk",
            jwk(keys.rsa.jwk, ["d", "p", "q", "dp", "dq", "qi", "key_ops"]),
            { name: "RSA-PSS", hash: "SHA-256" },
            true,
            ["verify"],
          ),
        ),
      ) === keys.rsa.spki,
    async () => subtle().exportKey("spki", await rsaPrivate("RSA-PSS")),
    async () => subtle().exportKey("raw", await rsaPrivate("RSA-PSS")),
    async () => subtle().exportKey("pkcs8", await rsaPublic("RSA-PSS")),
    async () => subtle().exportKey("raw", await rsaPublic("RSA-PSS")),
  ]),
);

export const rsaSignatures = query(() =>
  each([
    ...hashes.map((hash) => async () => {
      const signature = await subtle().sign(
        "RSASSA-PKCS1-v1_5",
        await rsaPrivate("RSASSA-PKCS1-v1_5", hash),
        data,
      );
      const wrong = new Uint8Array(signature.slice(0));
      wrong[9] ^= 1;
      const verifier = await rsaPublic("RSASSA-PKCS1-v1_5", hash);
      return [
        hex(signature),
        await subtle().verify({ name: "RSASSA-PKCS1-v1_5" }, verifier, signature, data),
        await subtle().verify("RSASSA-PKCS1-v1_5", verifier, wrong, data),
        await subtle().verify("RSASSA-PKCS1-v1_5", verifier, wrong.subarray(1), data),
      ];
    }),
    async () =>
      subtle().sign({ name: "RSA-PSS", saltLength: 32 }, await rsaPrivate("RSA-PSS"), data),
    async () =>
      subtle().sign(
        { name: "RSA-PSS", saltLength: 32 },
        await rsaPrivate("RSASSA-PKCS1-v1_5"),
        data,
      ),
    async () => subtle().sign("RSASSA-PKCS1-v1_5", await rsaPrivate("RSA-PSS"), data),
    async () => subtle().sign("RSASSA-PKCS1-v1_5", await rsaPublic("RSASSA-PKCS1-v1_5"), data),
    async () =>
      subtle().verify("RSASSA-PKCS1-v1_5", await rsaPrivate("RSASSA-PKCS1-v1_5"), data, data),
    async () =>
      subtle().verify(
        { name: "RSA-PSS", saltLength: 32 },
        await rsaPublic("RSA-PSS"),
        new Uint8Array(256),
        data,
      ),
    async () =>
      subtle().verify(
        { name: "RSA-PSS", saltLength: -1 },
        await rsaPublic("RSA-PSS"),
        new Uint8Array(256),
        data,
      ),
    async () =>
      subtle().verify(
        { name: "RSA-PSS", saltLength: 300 },
        await rsaPublic("RSA-PSS"),
        new Uint8Array(256),
        data,
      ),
    async () => subtle().encrypt({ name: "RSA-OAEP" }, await rsaPublic("RSA-OAEP"), data),
    async () => subtle().encrypt({ name: "RSA-OAEP" }, await rsaPublic("RSA-PSS"), data),
    async () =>
      subtle().decrypt({ name: "RSA-OAEP" }, await rsaPrivate("RSA-OAEP"), new Uint8Array(256)),
    async () =>
      subtle().decrypt(
        { name: "RSA-OAEP", label: data },
        await rsaPrivate("RSA-OAEP"),
        new Uint8Array(5),
      ),
    async () =>
      subtle().decrypt({ name: "RSA-OAEP" }, await rsaPublic("RSA-OAEP"), new Uint8Array(256)),
    async () => subtle().encrypt({ name: "RSA-OAEP" }, await rsaPrivate("RSA-OAEP"), data),
  ]),
);

const rsaAction = async (): Promise<string> =>
  each([
    ...hashes.map((hash) => async () => {
      const signer = await rsaPrivate("RSA-PSS", hash);
      const verifier = await rsaPublic("RSA-PSS", hash);
      const signature = await subtle().sign({ name: "RSA-PSS", saltLength: 20 }, signer, data);
      return [
        signature.byteLength,
        await subtle().verify({ name: "RSA-PSS", saltLength: 20 }, verifier, signature, data),
        await subtle().verify({ name: "RSA-PSS", saltLength: 21 }, verifier, signature, data),
        await subtle().verify(
          { name: "RSA-PSS", saltLength: 20 },
          verifier,
          signature,
          data.subarray(1),
        ),
      ];
    }),
    async () =>
      subtle().sign(
        { name: "RSA-PSS", saltLength: 1000 },
        await rsaPrivate("RSA-PSS", "SHA-512"),
        data,
      ),
    async () => {
      const signature = await subtle().sign(
        { name: "RSA-PSS", saltLength: 0 },
        await rsaPrivate("RSA-PSS"),
        data,
      );
      return hex(signature);
    },
    ...hashes.map((hash) => async () => {
      const sealed = await subtle().encrypt(
        { name: "RSA-OAEP" },
        await rsaPublic("RSA-OAEP", hash),
        data,
      );
      const labelled = await subtle().encrypt(
        { name: "RSA-OAEP", label: bytes("6c6162656c") },
        await rsaPublic("RSA-OAEP", hash),
        data,
      );
      const opener = await rsaPrivate("RSA-OAEP", hash);
      return [
        sealed.byteLength,
        hex(await subtle().decrypt({ name: "RSA-OAEP" }, opener, sealed)),
        hex(
          await subtle().decrypt(
            { name: "RSA-OAEP", label: bytes("6c6162656c") },
            opener,
            labelled,
          ),
        ),
        await subtle()
          .decrypt({ name: "RSA-OAEP" }, opener, labelled)
          .then(hex, (error: Error) => `${error.name}: ${error.message}`),
      ];
    }),
    async () =>
      subtle().encrypt(
        { name: "RSA-OAEP" },
        await rsaPublic("RSA-OAEP", "SHA-512"),
        new Uint8Array(127),
      ),
    async () =>
      (
        await subtle().encrypt(
          { name: "RSA-OAEP" },
          await rsaPublic("RSA-OAEP", "SHA-512"),
          new Uint8Array(126),
        )
      ).byteLength,
  ]);

export const rsaInAction = actionGeneric({ args: {}, handler: rsaAction });

const ecPrivate = (
  name: string,
  curve: (typeof curves)[number],
  usages: KeyUsage[] = name === "ECDSA" ? ["sign"] : ["deriveBits"],
) =>
  subtle().importKey("pkcs8", bytes(keys[curve].pkcs8), { name, namedCurve: curve }, true, usages);

const ecPublic = (
  name: string,
  curve: (typeof curves)[number],
  usages: KeyUsage[] = name === "ECDSA" ? ["verify"] : [],
) => subtle().importKey("raw", bytes(keys[curve].raw), { name, namedCurve: curve }, true, usages);

export const ecImports = query(() =>
  each([
    ...curves.map((curve) => async () => {
      const fromPkcs8 = await ecPrivate("ECDSA", curve);
      const fromSpki = await subtle().importKey(
        "spki",
        bytes(keys[curve].spki),
        { name: "ECDSA", namedCurve: curve },
        true,
        ["verify"],
      );
      const fromRaw = await ecPublic("ECDH", curve);
      const fromJwk = await subtle().importKey(
        "jwk",
        jwk(keys[curve].jwk),
        { name: "ECDSA", namedCurve: curve },
        true,
        ["sign"],
      );
      return [
        shape(fromPkcs8),
        shape(fromSpki),
        shape(fromRaw),
        shape(fromJwk),
        hex(await subtle().exportKey("pkcs8", fromPkcs8)) === keys[curve].pkcs8,
        hex(await subtle().exportKey("spki", fromSpki)) === keys[curve].spki,
        hex(await subtle().exportKey("raw", fromSpki)) === keys[curve].raw,
        hex(await subtle().exportKey("spki", fromRaw)) === keys[curve].spki,
        hex(await subtle().exportKey("pkcs8", fromJwk)),
        await subtle().exportKey("jwk", fromPkcs8),
        await subtle().exportKey("jwk", fromRaw),
      ];
    }),
    () =>
      subtle().importKey(
        "raw",
        bytes(keys["P-256"].raw),
        { name: "ECDSA", namedCurve: "P-384" },
        true,
        ["verify"],
      ),
    () =>
      subtle().importKey(
        "spki",
        bytes(keys["P-256"].spki),
        { name: "ECDSA", namedCurve: "P-384" },
        true,
        ["verify"],
      ),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys["P-256"].pkcs8),
        { name: "ECDSA", namedCurve: "P-384" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys["P-256"].jwk),
        { name: "ECDSA", namedCurve: "P-384" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "raw",
        bytes(keys["P-256"].raw).subarray(1),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["verify"],
      ),
    () =>
      subtle().importKey(
        "raw",
        new Uint8Array(65).fill(4),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["verify"],
      ),
    async () =>
      hex(
        await subtle().exportKey(
          "raw",
          await subtle().importKey(
            "raw",
            bytes(`02${keys["P-256"].raw.slice(2, 66)}`),
            { name: "ECDSA", namedCurve: "P-256" },
            true,
            ["verify"],
          ),
        ),
      ),
    () =>
      subtle().importKey(
        "spki",
        bytes(keys.rsa.spki),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["verify"],
      ),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys.rsa.pkcs8),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys.Ed25519.pkcs8),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey("spki", bytes("3000"), { name: "ECDSA", namedCurve: "P-256" }, true, [
        "verify",
      ]),
    () =>
      subtle().importKey("pkcs8", bytes("3000"), { name: "ECDSA", namedCurve: "P-256" }, true, [
        "sign",
      ]),
    () =>
      subtle().importKey(
        "raw",
        bytes(keys["P-256"].raw),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "raw",
        bytes(keys["P-256"].raw),
        { name: "ECDH", namedCurve: "P-256" },
        true,
        ["deriveBits"],
      ),
    () => ecPrivate("ECDSA", "P-256", ["verify"]),
    () => ecPrivate("ECDH", "P-256", ["sign"]),
    () => ecPrivate("ECDSA", "P-256", []),
    async () => shape(await ecPrivate("ECDH", "P-256", ["deriveKey", "deriveBits"])),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys["P-256"].jwk, ["d"]),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), crv: "P-384" },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), alg: "ES384" },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    async () =>
      shape(
        await subtle().importKey(
          "jwk",
          { ...jwk(keys["P-256"].jwk), alg: "ES384" },
          { name: "ECDH", namedCurve: "P-256" },
          true,
          ["deriveBits"],
        ),
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), x: keys["P-256"].jwk.y },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), x: "AAEC" },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        jwk(keys["P-256"].jwk, ["y"]),
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), d: keys["P-384"].jwk.d },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), d: keys["P-256"].jwk.x },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), kty: "OKP" },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), use: "enc" },
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys["P-256"].jwk), use: "enc" },
        { name: "ECDH", namedCurve: "P-256" },
        true,
        ["deriveBits"],
      ),
    () =>
      subtle()
        .importKey(
          "pkcs8",
          bytes(keys["P-256"].pkcs8),
          { name: "ecdsa", namedCurve: "P-256" },
          true,
          ["sign"],
        )
        .then(shape),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys["P-256"].pkcs8),
        { name: "ECDSA", namedCurve: "p-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey("pkcs8", bytes(keys["P-256"].pkcs8), { name: "ECDSA" } as never, true, [
        "sign",
      ]),
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys["P-256"].pkcs8),
        { name: "ECDSA", namedCurve: "P-192" },
        true,
        ["sign"],
      ),
  ]),
);

export const ecExports = query(() =>
  each([
    async () => subtle().exportKey("raw", await ecPrivate("ECDSA", "P-256")),
    async () => subtle().exportKey("spki", await ecPrivate("ECDSA", "P-256")),
    async () => subtle().exportKey("pkcs8", await ecPublic("ECDSA", "P-256")),
    async () =>
      subtle().exportKey(
        "jwk",
        await subtle().importKey(
          "pkcs8",
          bytes(keys["P-384"].pkcs8),
          { name: "ECDH", namedCurve: "P-384" },
          true,
          ["deriveKey"],
        ),
      ),
    async () =>
      subtle().exportKey(
        "jwk",
        await subtle().importKey(
          "pkcs8",
          bytes(keys["P-521"].pkcs8),
          { name: "ECDSA", namedCurve: "P-521" },
          false,
          ["sign"],
        ),
      ),
  ]),
);

export const ecdsaInQuery = query(() =>
  each([
    async () =>
      subtle().sign({ name: "ECDSA", hash: "SHA-256" }, await ecPrivate("ECDSA", "P-256"), data),
    async () =>
      subtle().sign({ name: "ECDSA", hash: "SHA-256" }, await ecPublic("ECDSA", "P-256"), data),
    async () =>
      subtle().sign({ name: "ECDSA", hash: "SHA-256" }, await ecPrivate("ECDH", "P-256"), data),
    async () => subtle().sign({ name: "ECDSA" } as never, await ecPrivate("ECDSA", "P-256"), data),
    async () =>
      subtle().verify(
        { name: "ECDSA", hash: "SHA-256" },
        await ecPrivate("ECDSA", "P-256"),
        new Uint8Array(64),
        data,
      ),
    ...curves.map((curve) => async () => {
      const verifier = await ecPublic("ECDSA", curve);
      const size = { "P-256": 64, "P-384": 96, "P-521": 132 }[curve];
      return [
        await subtle().verify(
          { name: "ECDSA", hash: "SHA-256" },
          verifier,
          new Uint8Array(size),
          data,
        ),
        await subtle().verify(
          { name: "ECDSA", hash: "SHA-256" },
          verifier,
          new Uint8Array(size).fill(1),
          data,
        ),
        await subtle().verify(
          { name: "ECDSA", hash: "SHA-256" },
          verifier,
          new Uint8Array(size).fill(255),
          data,
        ),
        await subtle().verify(
          { name: "ECDSA", hash: "SHA-256" },
          verifier,
          new Uint8Array(size + 1),
          data,
        ),
      ];
    }),
  ]),
);

const ecdsaAction = async (): Promise<string> =>
  each(
    curves.flatMap((curve) =>
      hashes.map((hash) => async () => {
        const signature = await subtle().sign(
          { name: "ECDSA", hash },
          await ecPrivate("ECDSA", curve),
          data,
        );
        const verifier = await subtle().importKey(
          "spki",
          bytes(keys[curve].spki),
          { name: "ECDSA", namedCurve: curve },
          true,
          ["verify"],
        );
        const wrong = new Uint8Array(signature.slice(0));
        wrong[3] ^= 1;
        return [
          curve,
          hash,
          signature.byteLength,
          await subtle().verify({ name: "ECDSA", hash }, verifier, signature, data),
          await subtle().verify({ name: "ECDSA", hash }, verifier, wrong, data),
          await subtle().verify(
            { name: "ECDSA", hash: hash === "SHA-1" ? "SHA-256" : "SHA-1" },
            verifier,
            signature,
            data,
          ),
        ];
      }),
    ),
  );

export const ecdsaInAction = actionGeneric({ args: {}, handler: ecdsaAction });

const peer = async (curve: (typeof curves)[number]) =>
  subtle().importKey(
    "raw",
    bytes(keys[curve].peer.raw),
    { name: "ECDH", namedCurve: curve },
    true,
    [],
  );

export const ecdh = query(() =>
  each([
    ...curves.map((curve) => async () => {
      const mine = await ecPrivate("ECDH", curve, ["deriveBits", "deriveKey"]);
      const theirs = await subtle().importKey(
        "pkcs8",
        bytes(keys[curve].peer.pkcs8),
        { name: "ECDH", namedCurve: curve },
        true,
        ["deriveBits"],
      );
      const mineOut = await subtle().deriveBits(
        { name: "ECDH", public: await peer(curve) },
        mine,
        null as never,
      );
      const theirsOut = await subtle().deriveBits(
        { name: "ECDH", public: await ecPublic("ECDH", curve) },
        theirs,
        null as never,
      );
      return [
        hex(mineOut),
        hex(mineOut) === hex(theirsOut),
        hex(await subtle().deriveBits({ name: "ECDH", public: await peer(curve) }, mine, 128)),
        hex(await subtle().deriveBits({ name: "ECDH", public: await peer(curve) }, mine, 0)),
      ];
    }),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await peer("P-256") },
        await ecPrivate("ECDH", "P-256"),
        12,
      ),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await peer("P-256") },
        await ecPrivate("ECDH", "P-256"),
        264,
      ),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await peer("P-256") },
        await ecPrivate("ECDH", "P-256"),
        undefined as never,
      ),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await peer("P-384") },
        await ecPrivate("ECDH", "P-256"),
        128,
      ),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await ecPublic("ECDSA", "P-256") },
        await ecPrivate("ECDH", "P-256"),
        128,
      ),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await ecPrivate("ECDH", "P-256") },
        await ecPrivate("ECDH", "P-256"),
        128,
      ),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await peer("P-256") },
        await ecPrivate("ECDSA", "P-256"),
        128,
      ),
    async () =>
      subtle().deriveBits({ name: "ECDH", public: await peer("P-256") }, await peer("P-256"), 128),
    async () =>
      subtle().deriveBits(
        { name: "ECDH", public: await peer("P-256") },
        await ecPrivate("ECDH", "P-256", ["deriveKey"]),
        128,
      ),
    async () => {
      const key = await subtle().deriveKey(
        { name: "ECDH", public: await peer("P-256") },
        await ecPrivate("ECDH", "P-256", ["deriveKey"]),
        { name: "AES-CBC", length: 256 },
        true,
        ["encrypt"],
      );
      return [shape(key), hex(await subtle().exportKey("raw", key))];
    },
    async () =>
      subtle().deriveKey(
        { name: "ECDH", public: await peer("P-256") },
        await ecPrivate("ECDH", "P-256", ["deriveKey"]),
        { name: "HMAC", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    async () => {
      const key = await subtle().deriveKey(
        { name: "ECDH", public: await peer("P-521") },
        await ecPrivate("ECDH", "P-521", ["deriveKey"]),
        { name: "HMAC", hash: "SHA-256" },
        true,
        ["sign"],
      );
      return [shape(key), hex(await subtle().exportKey("raw", key))];
    },
  ]),
);

const edPrivate = (usages: KeyUsage[] = ["sign"]) =>
  subtle().importKey("pkcs8", bytes(keys.Ed25519.pkcs8), "Ed25519", true, usages);

const edPublic = (usages: KeyUsage[] = ["verify"]) =>
  subtle().importKey("raw", bytes(keys.Ed25519.raw), { name: "ed25519" }, true, usages);

export const ed25519 = query(() =>
  each([
    async () => {
      const signer = await edPrivate();
      const verifier = await edPublic();
      const signature = await subtle().sign("Ed25519", signer, data);
      const wrong = new Uint8Array(signature.slice(0));
      wrong[0] ^= 1;
      return [
        shape(signer),
        shape(verifier),
        hex(signature),
        await subtle().verify("Ed25519", verifier, signature, data),
        await subtle().verify("Ed25519", verifier, wrong, data),
        await subtle().verify("Ed25519", verifier, signature.slice(1), data),
        await subtle().verify("Ed25519", verifier, signature, data.subarray(1)),
      ];
    },
    async () => {
      const signer = await subtle().importKey("jwk", jwk(keys.Ed25519.jwk), "Ed25519", true, [
        "sign",
      ]);
      return [
        hex(await subtle().sign({ name: "Ed25519" }, signer, data)),
        hex(await subtle().exportKey("pkcs8", signer)) === keys.Ed25519.pkcs8,
        await subtle().exportKey("jwk", signer),
      ];
    },
    async () => {
      const verifier = await subtle().importKey("spki", bytes(keys.Ed25519.spki), "Ed25519", true, [
        "verify",
      ]);
      return [
        hex(await subtle().exportKey("spki", verifier)) === keys.Ed25519.spki,
        hex(await subtle().exportKey("raw", verifier)) === keys.Ed25519.raw,
        await subtle().exportKey("jwk", verifier),
      ];
    },
    async () =>
      shape(
        await subtle().importKey("jwk", jwk(keys.Ed25519.jwk, ["d", "key_ops"]), "Ed25519", false, [
          "verify",
        ]),
      ),
    async () =>
      shape(
        await subtle().importKey(
          "jwk",
          { ...jwk(keys.Ed25519.jwk), alg: "EdDSA" },
          "Ed25519",
          false,
          ["sign"],
        ),
      ),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.Ed25519.jwk), alg: "ES256" }, "Ed25519", false, [
        "sign",
      ]),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.Ed25519.jwk), crv: "X25519" }, "Ed25519", false, [
        "sign",
      ]),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.Ed25519.jwk), kty: "EC" }, "Ed25519", false, [
        "sign",
      ]),
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys.Ed25519.jwk), x: keys.X25519.jwk.x },
        "Ed25519",
        false,
        ["sign"],
      ),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.Ed25519.jwk), d: "AAEC" }, "Ed25519", false, [
        "sign",
      ]),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.Ed25519.jwk), x: "AAEC" }, "Ed25519", false, [
        "sign",
      ]),
    () => subtle().importKey("raw", new Uint8Array(31), "Ed25519", true, ["verify"]),
    () => subtle().importKey("raw", bytes(keys.Ed25519.raw), "Ed25519", true, ["sign"]),
    () => subtle().importKey("pkcs8", bytes(keys.Ed25519.pkcs8), "Ed25519", true, ["verify"]),
    () => subtle().importKey("pkcs8", bytes(keys.X25519.pkcs8), "Ed25519", true, ["sign"]),
    () => subtle().importKey("spki", bytes(keys.X25519.spki), "Ed25519", true, ["verify"]),
    () => subtle().importKey("spki", bytes(keys["P-256"].spki), "Ed25519", true, ["verify"]),
    () => subtle().importKey("pkcs8", bytes("3000"), "Ed25519", true, ["sign"]),
    () => subtle().importKey("spki", bytes(`${keys.Ed25519.spki}00`), "Ed25519", true, ["verify"]),
    () => subtle().importKey("pkcs8", bytes(keys.Ed25519.pkcs8), "Ed25519", true, []),
    async () => subtle().exportKey("raw", await edPrivate()),
    async () => subtle().exportKey("spki", await edPrivate()),
    async () => subtle().exportKey("pkcs8", await edPublic()),
    async () => subtle().sign("Ed25519", await edPublic(), data),
    async () => subtle().verify("Ed25519", await edPrivate(), data, data),
    async () =>
      subtle().sign("Ed25519", await edPrivate(["sign"]).then(() => edPrivate()), "x" as never),
  ]),
);

const xPrivate = (usages: KeyUsage[] = ["deriveBits"]) =>
  subtle().importKey("pkcs8", bytes(keys.X25519.pkcs8), "X25519", true, usages);

const xPeer = () => subtle().importKey("raw", bytes(keys.X25519.peer.raw), "X25519", true, []);

export const x25519 = query(() =>
  each([
    async () => {
      const mine = await xPrivate(["deriveBits", "deriveKey"]);
      return [
        shape(mine),
        shape(await xPeer()),
        hex(await subtle().deriveBits({ name: "X25519", public: await xPeer() }, mine, 256)),
        hex(
          await subtle().deriveBits({ name: "X25519", public: await xPeer() }, mine, null as never),
        ),
        hex(await subtle().deriveBits({ name: "X25519", public: await xPeer() }, mine, 64)),
      ];
    },
    async () =>
      subtle().deriveBits({ name: "X25519", public: await xPeer() }, await xPrivate(), 264),
    async () =>
      subtle().deriveBits({ name: "X25519", public: await xPeer() }, await xPrivate(), 12),
    async () =>
      subtle().deriveBits({ name: "X25519", public: await xPrivate() }, await xPrivate(), 256),
    async () => subtle().deriveBits({ name: "X25519", public: await xPeer() }, await xPeer(), 256),
    async () =>
      subtle().deriveBits({ name: "X25519", public: await peer("P-256") }, await xPrivate(), 256),
    async () =>
      subtle().deriveBits(
        { name: "X25519", public: await xPeer() },
        await ecPrivate("ECDH", "P-256"),
        256,
      ),
    async () =>
      subtle().deriveBits(
        { name: "X25519", public: await xPeer() },
        await xPrivate(["deriveKey"]),
        256,
      ),
    async () =>
      subtle().deriveBits(
        {
          name: "X25519",
          public: await subtle().importKey("raw", new Uint8Array(32), "X25519", true, []),
        },
        await xPrivate(),
        256,
      ),
    async () => {
      const key = await subtle().deriveKey(
        { name: "X25519", public: await xPeer() },
        await xPrivate(["deriveKey"]),
        { name: "AES-GCM", length: 256 },
        true,
        ["encrypt"],
      );
      return hex(await subtle().exportKey("raw", key));
    },
    async () => {
      const mine = await subtle().importKey("jwk", jwk(keys.X25519.jwk), "X25519", true, [
        "deriveBits",
      ]);
      return [
        hex(await subtle().exportKey("pkcs8", mine)) === keys.X25519.pkcs8,
        await subtle().exportKey("jwk", mine),
        await subtle().exportKey("jwk", await xPeer()),
        hex(await subtle().exportKey("spki", await xPeer())),
        hex(
          await subtle().exportKey(
            "raw",
            await subtle().importKey("spki", bytes(keys.X25519.spki), "X25519", true, []),
          ),
        ) === keys.X25519.raw,
      ];
    },
    () =>
      subtle().importKey(
        "jwk",
        { ...jwk(keys.X25519.jwk), x: keys.X25519.peer.raw },
        "X25519",
        true,
        ["deriveBits"],
      ),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.X25519.jwk), crv: "Ed25519" }, "X25519", true, [
        "deriveBits",
      ]),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.X25519.jwk), use: "sig" }, "X25519", true, [
        "deriveBits",
      ]),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.X25519.jwk), alg: "ECDH-ES" }, "X25519", true, [
        "deriveBits",
      ]),
    () =>
      subtle().importKey("jwk", { ...jwk(keys.X25519.jwk), d: "AAEC" }, "X25519", true, [
        "deriveBits",
      ]),
    () => subtle().importKey("raw", bytes(keys.X25519.raw), "X25519", true, ["deriveBits"]),
    () => subtle().importKey("raw", new Uint8Array(33), "X25519", true, []),
    () => subtle().importKey("pkcs8", bytes(keys.Ed25519.pkcs8), "X25519", true, ["deriveBits"]),
    () => subtle().importKey("spki", bytes(keys.Ed25519.spki), "X25519", true, []),
    () => xPrivate(["sign"]),
    () => xPrivate([]),
    async () => subtle().exportKey("raw", await xPrivate()),
    async () => subtle().exportKey("spki", await xPrivate()),
    async () => subtle().exportKey("pkcs8", await xPeer()),
  ]),
);

const generatePairs = async (): Promise<string> =>
  each(
    (
      [
        [
          {
            name: "RSASSA-PKCS1-v1_5",
            modulusLength: 1024,
            publicExponent: bytes("010001"),
            hash: "SHA-256",
          },
          ["sign", "verify"],
        ],
        [
          { name: "RSA-PSS", modulusLength: 1024, publicExponent: bytes("03"), hash: "SHA-1" },
          ["sign"],
        ],
        [
          {
            name: "RSA-OAEP",
            modulusLength: 1024,
            publicExponent: bytes("010001"),
            hash: "SHA-512",
          },
          ["encrypt", "decrypt", "wrapKey", "unwrapKey"],
        ],
        [
          {
            name: "RSA-OAEP",
            modulusLength: 1024,
            publicExponent: bytes("010001"),
            hash: "SHA-512",
          },
          ["encrypt"],
        ],
        [
          {
            name: "RSA-OAEP",
            modulusLength: 256,
            publicExponent: bytes("010001"),
            hash: "SHA-512",
          },
          ["encrypt", "decrypt"],
        ],
        [
          { name: "RSA-OAEP", modulusLength: 1024, publicExponent: bytes("02"), hash: "SHA-512" },
          ["encrypt", "decrypt"],
        ],
        [
          {
            name: "RSA-OAEP",
            modulusLength: 1024,
            publicExponent: bytes("010001"),
            hash: "SHA-512",
          },
          ["sign"],
        ],
        [{ name: "RSA-OAEP", modulusLength: 1024, hash: "SHA-512" }, ["decrypt"]],
        [{ name: "ECDSA", namedCurve: "P-256" }, ["sign", "verify"]],
        [{ name: "ECDSA", namedCurve: "P-521" }, ["verify"]],
        [{ name: "ECDH", namedCurve: "P-384" }, ["deriveKey", "deriveBits"]],
        [{ name: "ECDH", namedCurve: "P-384" }, []],
        [{ name: "ECDH", namedCurve: "P-384" }, ["sign"]],
        [{ name: "ecdh", namedCurve: "P-384" }, ["deriveBits"]],
        ["Ed25519", ["sign", "verify"]],
        ["Ed25519", ["verify"]],
        ["Ed25519", ["deriveBits"]],
        [{ name: "X25519" }, ["deriveKey"]],
        [{ name: "X25519" }, []],
        [{ name: "X25519" }, ["sign"]],
      ] as const
    ).map(([algorithm, usages]) => async () => {
      const pair = await subtle().generateKey(algorithm as never, false, usages as never);
      if (!("privateKey" in pair)) return "not a pair";
      const exported = await subtle().exportKey("jwk", pair.publicKey);
      return [
        shape(pair.privateKey),
        shape(pair.publicKey),
        Object.keys(pair),
        Object.keys(exported).sort(),
      ];
    }),
  );

export const generatePairsInAction = actionGeneric({ args: {}, handler: generatePairs });

const roundTrips = async (): Promise<string> => {
  const out: unknown[] = [];
  const rsa = await subtle().generateKey(
    {
      name: "RSASSA-PKCS1-v1_5",
      modulusLength: 2048,
      publicExponent: bytes("010001"),
      hash: "SHA-256",
    },
    true,
    ["sign", "verify"],
  );
  const signature = await subtle().sign("RSASSA-PKCS1-v1_5", rsa.privateKey, data);
  out.push(
    signature.byteLength,
    await subtle().verify("RSASSA-PKCS1-v1_5", rsa.publicKey, signature, data),
  );
  const ec = await subtle().generateKey({ name: "ECDH", namedCurve: "P-256" }, true, [
    "deriveBits",
  ]);
  const other = await subtle().generateKey({ name: "ECDH", namedCurve: "P-256" }, true, [
    "deriveBits",
  ]);
  out.push(
    hex(
      await subtle().deriveBits({ name: "ECDH", public: other.publicKey }, ec.privateKey, 256),
    ) ===
      hex(await subtle().deriveBits({ name: "ECDH", public: ec.publicKey }, other.privateKey, 256)),
  );
  const ed = await subtle().generateKey("Ed25519", true, ["sign", "verify"]);
  out.push(
    await subtle().verify(
      "Ed25519",
      ed.publicKey,
      await subtle().sign("Ed25519", ed.privateKey, data),
      data,
    ),
  );
  const x = await subtle().generateKey({ name: "X25519" }, true, ["deriveBits"]);
  const y = await subtle().generateKey({ name: "X25519" }, true, ["deriveBits"]);
  out.push(
    hex(await subtle().deriveBits({ name: "X25519", public: y.publicKey }, x.privateKey, 256)) ===
      hex(await subtle().deriveBits({ name: "X25519", public: x.publicKey }, y.privateKey, 256)),
  );
  const exported = await subtle().exportKey("pkcs8", ed.privateKey);
  const again = await subtle().importKey("pkcs8", exported, "Ed25519", true, ["sign"]);
  out.push(
    hex(await subtle().sign("Ed25519", again, data)) ===
      hex(await subtle().sign("Ed25519", ed.privateKey, data)),
  );
  out.push(exported.byteLength, (await subtle().exportKey("spki", ec.publicKey)).byteLength);
  out.push(
    (await subtle().exportKey("pkcs8", ec.privateKey)).byteLength,
    (await subtle().exportKey("raw", ec.publicKey)).byteLength,
  );
  return answer(out);
};

export const roundTripsInAction = actionGeneric({ args: {}, handler: roundTrips });

export const pairsInQuery = query(() =>
  each([
    () => subtle().generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign"]),
    () => subtle().generateKey({ name: "ECDSA", namedCurve: "P-999" } as never, true, ["sign"]),
    () =>
      subtle().generateKey(
        { name: "RSA-PSS", modulusLength: 1024, publicExponent: bytes("03"), hash: "SHA-1" },
        true,
        ["sign"],
      ),
    () => subtle().generateKey({ name: "X25519" }, true, ["sign"]),
  ]),
);

export const otherImports = query(() =>
  each([
    () =>
      subtle().importKey(
        "pkcs8",
        bytes(keys.pss.pkcs8),
        { name: "RSA-PSS", hash: "SHA-256" },
        true,
        ["sign"],
      ),
    () =>
      subtle().importKey("spki", bytes(keys.pss.spki), { name: "RSA-PSS", hash: "SHA-256" }, true, [
        "verify",
      ]),
    async () => {
      const key = await subtle().importKey(
        "jwk",
        keys.leading,
        { name: "ECDSA", namedCurve: "P-256" },
        true,
        ["sign"],
      );
      return [
        shape(key),
        await subtle().exportKey("jwk", key),
        hex(await subtle().exportKey("pkcs8", key)),
      ];
    },
    async () => {
      const key = await subtle().importKey(
        "jwk",
        keys.leading,
        { name: "ECDH", namedCurve: "P-256" },
        true,
        ["deriveBits"],
      );
      return hex(
        await subtle().deriveBits({ name: "ECDH", public: await peer("P-256") }, key, 256),
      );
    },
  ]),
);
