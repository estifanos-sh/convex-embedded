// `crypto`, `Crypto`, `SubtleCrypto` and `CryptoKey` as Convex's runtime shapes them
// (`udf-runtime/src/00_crypto.ts`), `getRandomValues` and `randomUUID`, `digest`, and how
// `crypto.subtle` refuses what it does not implement.
import { actionGeneric, queryGeneric } from "convex/server";

import { answer, caught, each, mutation, query } from "./lib.ts";

const hex = (buffer: ArrayBuffer): string =>
  Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");

const described = (target: object, name: PropertyKey): unknown => {
  const found = Object.getOwnPropertyDescriptor(target, name);
  if (found === undefined) return "absent";
  return {
    enumerable: found.enumerable,
    configurable: found.configurable,
    writable: found.writable ?? "accessor",
    kind: "get" in found ? "accessor function" : typeof found.value,
  };
};

export const globalShape = query(() => [
  typeof crypto,
  Object.prototype.toString.call(crypto),
  crypto instanceof Crypto,
  Object.getPrototypeOf(crypto) === Crypto.prototype,
  Object.getOwnPropertyNames(crypto),
  described(globalThis, "crypto"),
  described(globalThis, "Crypto"),
  described(globalThis, "SubtleCrypto"),
  described(globalThis, "CryptoKey"),
  Object.keys(globalThis).filter((name) => /crypt/i.test(name)),
]);

export const classShape = query(() =>
  [Crypto, SubtleCrypto, CryptoKey].map((type) => [
    type.name,
    type.length,
    typeof type,
    Object.getOwnPropertyNames(type.prototype).sort(),
    Object.keys(type.prototype),
    Reflect.get(type.prototype, Symbol.toStringTag),
    described(type.prototype, Symbol.toStringTag),
  ]),
);

export const prototypeMembers = query(() => [
  ...["getRandomValues", "randomUUID", "subtle", "constructor"].map((name) => [
    name,
    described(Crypto.prototype, name),
  ]),
  ...[
    "encrypt",
    "decrypt",
    "sign",
    "verify",
    "digest",
    "generateKey",
    "deriveKey",
    "deriveBits",
    "importKey",
    "exportKey",
    "wrapKey",
    "unwrapKey",
  ].map((name) => [
    name,
    described(SubtleCrypto.prototype, name),
    Reflect.get(SubtleCrypto.prototype, name).length,
  ]),
  Crypto.prototype.getRandomValues.length,
  Crypto.prototype.randomUUID.length,
]);

export const subtleShape = query(() => [
  crypto.subtle === crypto.subtle,
  crypto.subtle instanceof SubtleCrypto,
  Object.prototype.toString.call(crypto.subtle),
  Object.getOwnPropertyNames(crypto.subtle),
  String(crypto.subtle),
  String(crypto),
  Reflect.get(crypto, "inspect")?.call(crypto),
  Reflect.get(crypto.subtle, "inspect")?.call(crypto.subtle),
  typeof Object.getOwnPropertyDescriptor(Crypto.prototype, "subtle")?.get,
]);

export const cryptoKeyConstructor = query(() =>
  each([
    () => new CryptoKey(),
    () => Reflect.apply(CryptoKey, undefined, []),
    () => Object.prototype.toString.call(Object.create(CryptoKey.prototype)),
    () => CryptoKey.prototype.constructor === CryptoKey,
  ]),
);

export const cryptoConstructor = query(() => Reflect.construct(Crypto, []));

export const subtleConstructor = query(() => Reflect.construct(SubtleCrypto, []));

export const cryptoConstructorCaught = queryGeneric({
  args: {},
  handler: async () => {
    try {
      Reflect.construct(Crypto, []);
      return answer("constructed");
    } catch (error) {
      return answer(caught(error));
    }
  },
});

export const getRandomValuesTypes = query(() =>
  each(
    [
      () => new Int8Array(32),
      () => new Uint8Array(32),
      () => new Uint8ClampedArray(32),
      () => new Int16Array(4),
      () => new Uint16Array(4),
      () => new Int32Array(8),
      () => new Uint32Array(8),
      () => new BigInt64Array(8),
      () => new BigUint64Array(8),
      () => new DataView(new ArrayBuffer(16)),
      () => new Uint8Array(new ArrayBuffer(32), 8, 8),
    ].map((make) => () => {
      const array = make();
      const returned = crypto.getRandomValues(array);
      const view = new Uint8Array(array.buffer, array.byteOffset, array.byteLength);
      return [returned === array, view.some((byte) => byte !== 0), array.byteLength];
    }),
  ),
);

export const getRandomValuesOutside = query(() => {
  const buffer = new Uint8Array(32);
  crypto.getRandomValues(new Uint8Array(buffer.buffer, 8, 8));
  return [
    buffer.slice(0, 8).every((byte) => byte === 0),
    buffer.slice(16).every((byte) => byte === 0),
  ];
});

export const getRandomValuesRefusals = query(() =>
  each([
    () => Reflect.apply(Reflect.get(crypto, "getRandomValues"), crypto, []),
    () => crypto.getRandomValues(new Float32Array(4)),
    () => crypto.getRandomValues(new Float64Array(4)),
    () => crypto.getRandomValues(new Uint8Array(65536)).length,
    () => crypto.getRandomValues(new Uint8Array(65537)),
    () => crypto.getRandomValues(new Uint32Array(16385)),
    () => crypto.getRandomValues(new Uint8Array(0)).length,
    () => Reflect.apply(Reflect.get(crypto, "getRandomValues"), crypto, [{}]),
    () => Reflect.apply(Reflect.get(crypto, "getRandomValues"), crypto, [[1, 2, 3]]),
    () => Reflect.apply(Reflect.get(crypto, "getRandomValues"), crypto, [null]),
    () => Reflect.apply(Reflect.get(crypto, "getRandomValues"), crypto, [new ArrayBuffer(8)]),
    () => Reflect.apply(Reflect.get(crypto, "getRandomValues"), crypto, [{ byteLength: 4 }]),
    () => Reflect.apply(Reflect.get(crypto, "getRandomValues"), {}, [new Uint8Array(4)]).length,
  ]),
);

export const randomUUIDShape = query(() => {
  const ids = [crypto.randomUUID(), crypto.randomUUID(), crypto.randomUUID()];
  return [
    ids.every((id) =>
      /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id),
    ),
    new Set(ids).size,
    Reflect.apply(Reflect.get(crypto, "randomUUID"), undefined, []).length,
  ];
});

const message = Uint8Array.from("The quick brown fox jumps over the lazy dog", (c) =>
  c.charCodeAt(0),
);

const digests = async (): Promise<unknown[]> => [
  hex(await crypto.subtle.digest("SHA-1", message)),
  hex(await crypto.subtle.digest("SHA-256", message)),
  hex(await crypto.subtle.digest("SHA-384", message)),
  hex(await crypto.subtle.digest("SHA-512", message)),
  hex(await crypto.subtle.digest("SHA-256", new Uint8Array())),
  hex(await crypto.subtle.digest({ name: "sha-256" }, message.buffer)),
  hex(await crypto.subtle.digest("Sha-512", new DataView(message.buffer, 4, 5))),
  hex(await crypto.subtle.digest("SHA-1", new Uint16Array([1, 2, 3]))),
  hex(await crypto.subtle.digest({ name: "SHA-1", length: 3 } as never, message.subarray(10))),
  (await crypto.subtle.digest("SHA-256", message)) instanceof ArrayBuffer,
];

export const digestVectors = query(digests);

export const digestRefusals = query(() =>
  each([
    () => Reflect.apply(Reflect.get(crypto.subtle, "digest"), crypto.subtle, []),
    () => Reflect.apply(Reflect.get(crypto.subtle, "digest"), crypto.subtle, ["SHA-256"]),
    () => crypto.subtle.digest("SHA-224", message),
    () => crypto.subtle.digest("MD5", message),
    () => crypto.subtle.digest("SHA256", message),
    () => crypto.subtle.digest({ name: "SHA-999" }, message),
    () => crypto.subtle.digest({} as never, message),
    () => crypto.subtle.digest(7 as never, message),
    () => crypto.subtle.digest(null as never, message),
    () => crypto.subtle.digest({ name: 7 } as never, message),
    () => crypto.subtle.digest("SHA-256", "text" as never),
    () => crypto.subtle.digest("SHA-256", [1, 2, 3] as never),
    () => crypto.subtle.digest("SHA-256", null as never),
    () => crypto.subtle.digest("SHA-256", {} as never),
    () => crypto.subtle.digest("SHA-256", undefined as never),
    () => crypto.subtle.digest("SHA-256", 5 as never),
  ]),
);

export const digestOrder = query(() => {
  const order: string[] = [];
  const pending = crypto.subtle.digest("SHA-256", message).then(() => order.push("settled"));
  order.push("returned");
  return pending.then(() => order);
});

export const notImplemented = query(() =>
  crypto.subtle.wrapKey("raw", {} as never, {} as never, "AES-KW"),
);

export const unwrapNotImplemented = query(() =>
  crypto.subtle.unwrapKey("raw", new Uint8Array(), {} as never, "AES-KW", "HMAC", true, []),
);

export const notImplementedCaught = queryGeneric({
  args: {},
  handler: async () => {
    try {
      await crypto.subtle.wrapKey("raw", {} as never, {} as never, "AES-KW");
      return answer("wrapped");
    } catch (error) {
      return answer(caught(error));
    }
  },
});

export const randomnessInQuery = query(() =>
  each([
    () => crypto.subtle.generateKey({ name: "AES-GCM", length: 128 }, true, ["encrypt"]),
    () => crypto.subtle.generateKey("Ed25519", true, ["sign"]),
    () => crypto.subtle.generateKey({ name: "foo" }, true, ["sign"]),
    () => crypto.subtle.generateKey({ name: "AES-KW", length: 128 }, true, ["wrapKey"]),
  ]),
);

const generated = async (): Promise<string> => {
  const key = await crypto.subtle.generateKey({ name: "HMAC", hash: "SHA-256" }, true, ["sign"]);
  return answer([key instanceof CryptoKey, (await crypto.subtle.exportKey("raw", key)).byteLength]);
};

export const randomnessInAction = actionGeneric({ args: {}, handler: generated });

export const randomnessInMutation = mutation(() =>
  each([
    () => crypto.subtle.generateKey({ name: "HMAC", hash: "SHA-1" }, true, ["sign"]),
    () => crypto.subtle.generateKey({ name: "X25519" }, true, ["deriveBits"]),
    () => [crypto.getRandomValues(new Uint8Array(8)).length, crypto.randomUUID().length],
  ]),
);
