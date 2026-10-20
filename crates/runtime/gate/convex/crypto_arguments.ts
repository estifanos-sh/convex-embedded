// How `crypto.subtle` reads its arguments in Convex's runtime: its ops take them through
// serde_v8 (`crates/isolate/src/ops/subtle_crypto`), so a value of the wrong type fails with
// serde_v8's words, an algorithm name is matched without case, and a key's checks run in the
// order the op reads its arguments.
import { each, query } from "./lib.ts";

const data = new Uint8Array([1, 2, 3, 4]);
const raw16 = new Uint8Array(16).fill(7);

const hmac = (usages: KeyUsage[] = ["sign", "verify"]) =>
  crypto.subtle.importKey("raw", raw16, { name: "HMAC", hash: "SHA-256" }, true, usages);

export const valueKinds = query(() =>
  each(
    [
      true,
      false,
      1.5,
      -1,
      Number.NaN,
      BigInt(7),
      Symbol("s"),
      () => 1,
      async () => 1,
      function* generator() {
        yield 1;
      },
      new Map(),
      new Set(),
      new WeakMap(),
      new Date(0),
      /x/,
      Promise.resolve(1),
      Object.assign(Object.create(null), { a: 1 }),
      Reflect.construct(String, ["s"]),
      Reflect.construct(Number, [1]),
      Reflect.construct(Boolean, [true]),
      new Error("e"),
    ].map((value) => () => crypto.subtle.digest("SHA-256", value as never)),
  ),
);

export const hashForms = query(() =>
  each(
    [
      "sha-1",
      "SHA-1",
      { name: "sha-384" },
      { name: "SHA-512", hash: 1 },
      { name: undefined },
      { other: 1 },
      { name: null },
      { name: ["SHA-1"] },
      { name: Reflect.construct(String, ["SHA-1"]) },
      Reflect.construct(String, ["SHA-1"]),
      7,
      1.5,
      true,
      null,
      undefined,
      [],
      BigInt(1),
      new Uint8Array(2),
      new Map([["name", "SHA-1"]]),
    ].map((hash) => async () => {
      const key = await crypto.subtle.importKey(
        "raw",
        raw16,
        { name: "HMAC", hash: hash as never },
        true,
        ["sign"],
      );
      return Reflect.get(key.algorithm, "hash");
    }),
  ),
);

export const algorithmNames = query(() =>
  each(
    [
      "hmac",
      { name: "Hmac", hash: "SHA-1" },
      { name: "HMAC" },
      { hash: "SHA-1" },
      { name: "" },
      "",
      7,
      null,
      undefined,
      [],
      { name: 7 },
      { name: null },
      { name: { toString: () => "hmac" }, hash: "SHA-1" },
      "RSA-OAEP",
      { name: "rsa-oaep", hash: "SHA-1" },
      { name: "RSA-OAEP", hash: "SHA-1" },
      { name: "ecdsa", namedCurve: "P-256" },
      { name: "ECDSA" },
      { name: "ECDSA", namedCurve: "P-192" },
      { name: "aes-gcm" },
      "X448",
    ].map(
      (algorithm) => () =>
        crypto.subtle.importKey("raw", raw16, algorithm as never, true, ["sign"]),
    ),
  ),
);

export const importArguments = query(() =>
  each([
    () =>
      Reflect.apply(Reflect.get(crypto.subtle, "importKey"), crypto.subtle, [
        "raw",
        raw16,
        "HMAC",
        true,
      ]),
    () => crypto.subtle.importKey("RAW" as never, raw16, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey(7 as never, raw16, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("jwk", raw16 as never, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("raw", { kty: "oct" } as never, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("pkcs8", { kty: "oct" } as never, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("raw", "text" as never, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("raw", null as never, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("jwk", null as never, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("jwk", 7 as never, "AES-GCM", true, ["encrypt"]),
    () => crypto.subtle.importKey("jwk", { kty: 7 } as never, "AES-GCM", true, ["encrypt"]),
    () =>
      crypto.subtle.importKey("jwk", { kty: "oct", ext: "yes" } as never, "AES-GCM", true, [
        "encrypt",
      ]),
    () =>
      crypto.subtle.importKey(
        "jwk",
        { kty: "oct", key_ops: "encrypt" } as never,
        "AES-GCM",
        true,
        [],
      ),
    () =>
      crypto.subtle.importKey("jwk", { kty: "oct", oth: [{ r: 1 }] } as never, "AES-GCM", true, []),
    () => crypto.subtle.importKey("raw", raw16, "AES-GCM", true, "encrypt" as never),
    () => crypto.subtle.importKey("raw", raw16, "AES-GCM", true, ["Encrypt"] as never),
    () => crypto.subtle.importKey("raw", raw16, "AES-GCM", true, [7] as never),
    () => crypto.subtle.importKey("raw", raw16, "AES-GCM", true, null as never),
    () => crypto.subtle.importKey("raw", raw16, "AES-GCM", true, undefined as never),
    () => crypto.subtle.importKey("raw", raw16, "AES-GCM", true, new Set(["encrypt"]) as never),
    () => crypto.subtle.importKey("raw", raw16, "AES-GCM", true, []),
    async () =>
      (await crypto.subtle.importKey("raw", raw16, "AES-GCM", "yes" as never, ["encrypt"]))
        .extractable,
    async () =>
      (await crypto.subtle.importKey("raw", raw16, "AES-GCM", 1 as never, ["encrypt"])).extractable,
    async () =>
      (await crypto.subtle.importKey("raw", raw16, "AES-GCM", undefined as never, ["encrypt"]))
        .extractable,
    async () =>
      (
        await crypto.subtle.importKey("raw", raw16, "AES-GCM", true, [
          "encrypt",
          "decrypt",
          "encrypt",
        ])
      ).usages,
    async () =>
      (await crypto.subtle.importKey("raw", raw16, "AES-GCM", true, ["decrypt", "encrypt"])).usages,
  ]),
);

export const keyArguments = query(() =>
  each([
    async () => crypto.subtle.sign("HMAC", {} as never, data),
    async () => crypto.subtle.sign("HMAC", 7 as never, data),
    async () => crypto.subtle.sign("HMAC", null as never, data),
    async () => crypto.subtle.sign("HMAC", await hmac(), "text" as never),
    async () => crypto.subtle.sign({ name: "foo" }, await hmac(), data),
    async () => crypto.subtle.sign({ name: "foo" }, 7 as never, data),
    async () => crypto.subtle.sign("HMAC", await hmac(["verify"]), data),
    async () => crypto.subtle.verify("HMAC", await hmac(["sign"]), data, data),
    async () => crypto.subtle.sign("ECDSA", await hmac(), data),
    async () => crypto.subtle.sign({ name: "ECDSA", hash: "SHA-1" }, await hmac(), data),
    async () => crypto.subtle.sign({ name: "RSA-PSS" }, await hmac(), data),
    async () => crypto.subtle.sign({ name: "RSA-PSS", saltLength: 8 }, await hmac(), data),
    async () => crypto.subtle.sign("RSASSA-PKCS1-v1_5", await hmac(), data),
    async () => crypto.subtle.sign("Ed25519", await hmac(), data),
    async () => crypto.subtle.encrypt("HMAC", await hmac(), data),
    async () => crypto.subtle.encrypt({ name: "AES-GCM" }, await hmac(), data),
    async () => crypto.subtle.encrypt({ name: "AES-GCM", iv: data }, await hmac(), data),
    async () =>
      crypto.subtle.encrypt({ name: "AES-GCM", iv: data }, await hmac(["encrypt"] as never), data),
    async () => crypto.subtle.exportKey("raw", {} as never),
    async () => crypto.subtle.exportKey("RAW" as never, await hmac()),
    async () => crypto.subtle.exportKey("spki", await hmac()),
    async () => crypto.subtle.exportKey("pkcs8", await hmac()),
    async () => crypto.subtle.deriveBits("HKDF", await hmac(), 8),
    async () => crypto.subtle.deriveBits({ name: "foo" }, await hmac(), 8),
    async () => crypto.subtle.deriveBits("X25519", await hmac(), 8),
    async () => crypto.subtle.deriveBits({ name: "X25519" }, await hmac(), 8),
    async () => crypto.subtle.deriveBits({ name: "X25519", public: 7 } as never, await hmac(), 8),
    async () => crypto.subtle.deriveBits({ name: "X25519", public: await hmac() }, await hmac(), 8),
    async () => crypto.subtle.deriveBits({ name: "ECDH", public: 7 } as never, await hmac(), 8),
    async () => crypto.subtle.deriveBits({ name: "ECDH" }, await hmac(), 8),
    async () => crypto.subtle.deriveBits({ name: "ECDH", public: await hmac() }, await hmac(), 8),
  ]),
);

export const hmacKeys = query(() =>
  each([
    async () => {
      const key = await hmac();
      return [key.type, key.extractable, key.usages, key.algorithm, Object.keys(key)];
    },
    async () => {
      const key = await hmac();
      return [
        Object.getOwnPropertyNames(key),
        Object.getOwnPropertyDescriptor(key, "type"),
        Object.getOwnPropertyDescriptor(key, "usages"),
        Object.getPrototypeOf(key.algorithm) === null,
        Object.getPrototypeOf(Reflect.get(key.algorithm, "hash")) === null,
        Array.isArray(key.usages),
        Object.isFrozen(key.usages),
        Object.isFrozen(key),
        Object.isExtensible(key),
        key.algorithm === key.algorithm,
        key.usages === key.usages,
        JSON.stringify(key),
        String(key),
      ];
    },
    async () => {
      const key = await hmac();
      Reflect.set(key, "type", "public");
      Reflect.set(key, "extra", 1);
      key.usages.push("encrypt");
      Reflect.set(key.algorithm, "name", "AES-GCM");
      return [key.type, Reflect.get(key, "extra"), Reflect.deleteProperty(key, "type"), key.usages];
    },
    async () => {
      const key = await hmac();
      key.usages.length = 0;
      return [key.usages, await crypto.subtle.sign("HMAC", key, data).then((s) => s.byteLength)];
    },
    async () => {
      const key = await hmac();
      Reflect.set(key.algorithm, "name", "AES-GCM");
      return (await crypto.subtle.exportKey("jwk", key)).alg;
    },
  ]),
);
