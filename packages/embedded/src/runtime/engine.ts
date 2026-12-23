/** {@link Installed} */

import type { JSONValue } from "convex/values";

import type { Forged } from "../../../../docs/spec/errors/codes.yaml";
import type { Embedded } from "../../../../docs/spec/errors/names.yaml";
import type { EmbeddedData } from "../lib/error";
import type { NativeShim } from "./chunks";
import { Ported } from "./ported";
import type { IntlNatives } from "./globals/intl/natives";
import type { Syscalls } from "../../../../docs/spec/errors/unsupported.yaml";
import type {
  Asked,
  Cloned,
  Computed,
  Continued,
  Encoded,
  Fetched,
  Installed,
  Keyed,
  Parsed,
  Recorded,
  Spelled,
  Timed,
  Uncaught,
} from "../../../../docs/spec/runtime/shim.yaml";
import type { Await, Import, Kind } from "../../../../docs/spec/runtime/modules.yaml";
import type { Seeded } from "../../../../docs/spec/runtime/handlers.yaml";
import type { Drawn } from "../../../../docs/spec/runtime/globals.yaml";

// docs/engineering/lexicon.yaml, Port
/** {@link Asked} {@link Spelled} */
export interface EnginePort {
  /** {@link Asked} */
  read(op: number, argument: JSONValue): Promise<unknown>;
  /** {@link Asked} */
  write(op: number, argument: JSONValue): Promise<unknown>;
  /** {@link Asked} */
  sync(op: number, argument: JSONValue): unknown;
  /** {@link Asked} */
  effect(op: number, argument: JSONValue): Promise<unknown>;
}

/** {@link Asked} {@link Spelled} */
export interface NativePort {
  read(op: number, argument: string): Promise<unknown>;
  write(op: number, argument: string): Promise<unknown>;
  sync(op: number, argument: string): unknown;
  effect(op: number, argument: string): Promise<unknown>;
}

/** {@link Timed} */
export interface NativeClock {
  now(): number;
  origin(): number;
}

/** {@link Drawn} */
export interface NativeRandom {
  bytes(count: number): ArrayBuffer;
  uuid(): string;
  /** {@link Seeded} */
  enter(seed: number): unknown;
  leave(caller: unknown): void;
}

/** {@link Computed} */
export interface NativeRun {
  kind(): "query" | "mutation" | "action";
  /** {@link Kind} */
  importing(): boolean;
  /** {@link Uncaught} */
  fail(message: string): never;
  /** {@link Syscalls} */
  unsupported(message: string): never;
  /** {@link Cloned} */
  proxy(value: unknown): boolean;
  /** {@link Timed} */
  hold(id: number, task: () => void): void;
  /** {@link Timed} */
  held(id: number): (() => void) | undefined;
  /** {@link Timed} */
  release(id: number): void;
}

/** {@link Continued} */
export interface NativeContext {
  /** {@link Continued} */
  get(): unknown;
  /** {@link Continued} */
  set(value: unknown): void;
}

/** {@link Encoded} */
export interface EncodedInto {
  bytes: Uint8Array;
  /** {@link Encoded} */
  read: number;
  written: number;
}

/** {@link Encoded} */
export interface NativeText {
  /** {@link Encoded} */
  encode(text: string): Uint8Array;
  into(text: string, space: number): EncodedInto;
  /** {@link Spelled} */
  size(text: string): number;
  /** {@link Encoded} */
  label(label: string): string | null;
  /** {@link Encoded} */
  decode(bytes: Uint8Array, encoding: string, fatal: boolean, ignoreBOM: boolean): string;
  /** {@link Encoded} */
  decoder(encoding: string, fatal: boolean, ignoreBOM: boolean): object;
  /** {@link Encoded} */
  stream(bytes: Uint8Array, decoder: object, stream: boolean): string;
  atob(encoded: string): { decoded?: string; error?: string };
  btoa(text: string): { encoded?: string; error?: string };
}

/** {@link Parsed} */
export interface UrlParts {
  href: string;
  origin: string;
  protocol: string;
  username: string;
  password: string;
  host: string;
  hostname: string;
  port: string;
  pathname: string;
  search: string;
  hash: string;
}

/** {@link Parsed} */
export type UrlPart =
  | "hash"
  | "host"
  | "hostname"
  | "href"
  | "password"
  | "protocol"
  | "port"
  | "pathname"
  | "search"
  | "searchParams"
  | "username";

/** {@link Parsed} */
export interface NativeUrl {
  /** {@link Parsed} */
  parse(url: string, base: string | null): UrlParts;
  /** {@link Parsed} */
  update(href: string, part: UrlPart, value: string | Array<[string, string]>): UrlParts;
  /** {@link Parsed} */
  pairs(query: string): Array<[string, string]>;
  /** {@link Parsed} */
  serialize(pairs: Array<[string, string]>): string;
  /** {@link Parsed} */
  mime(contentType: string): { essence: string; boundary: string | null } | null;
  /** {@link Fetched} */
  multipart(
    contentType: string,
    bytes: Uint8Array,
  ): Array<{
    name: string;
    text: string | null;
    file: { contentType: string | null; fileName: string | null; data: ArrayBuffer } | null;
  }>;
}

/** {@link Keyed} */
export interface NativeCrypto {
  /** {@link Keyed} */
  entropy(): void;
  /** {@link Keyed} */
  random(count: number): Uint8Array;
  /** {@link Keyed} */
  decode(text: string): Uint8Array | null;
  /** {@link Keyed} */
  encode(bytes: Uint8Array): string;
  digest(hash: string, data: Uint8Array): ArrayBuffer;
  hmac(hash: string, secret: Uint8Array, data: Uint8Array): ArrayBuffer;
  hmacVerify(hash: string, secret: Uint8Array, data: Uint8Array, signature: Uint8Array): boolean;
  cbc(encrypt: boolean, secret: Uint8Array, iv: Uint8Array, data: Uint8Array): ArrayBuffer;
  /** {@link Keyed} */
  ctr(secret: Uint8Array, counter: Uint8Array, length: number, data: Uint8Array): ArrayBuffer;
  gcm(
    encrypt: boolean,
    secret: Uint8Array,
    iv: Uint8Array,
    additional: Uint8Array,
    tagBytes: number,
    data: Uint8Array,
  ): ArrayBuffer;
  pbkdf2(
    hash: string,
    secret: Uint8Array,
    salt: Uint8Array,
    iterations: number,
    bytes: number,
  ): ArrayBuffer;
  hkdf(
    hash: string,
    secret: Uint8Array,
    salt: Uint8Array,
    info: Uint8Array,
    bytes: number,
  ): ArrayBuffer;
  /** {@link Keyed} */
  rsaPkcs8(der: Uint8Array): NativeRsaKey;
  /** {@link Keyed} */
  rsaSpki(der: Uint8Array): NativeRsaKey;
  /** {@link Keyed} */
  rsaJwk(
    n: string,
    e: string,
    d: string,
    p: string | null,
    q: string | null,
    dp: string | null,
    dq: string | null,
    qi: string | null,
  ): NativeRsaKey;
  /** {@link Keyed} */
  rsaPublic(n: string, e: string): NativeRsaKey;
  /** {@link Keyed} */
  rsaMembers(der: Uint8Array): Record<string, string>;
  rsaExport(format: "pkcs8" | "spki", der: Uint8Array, n: Uint8Array, e: Uint8Array): ArrayBuffer;
  rsaSign(der: Uint8Array, pss: boolean, hash: string, salt: number, data: Uint8Array): ArrayBuffer;
  rsaVerify(
    n: Uint8Array,
    e: Uint8Array,
    pss: boolean,
    hash: string,
    salt: number,
    signature: Uint8Array,
    data: Uint8Array,
  ): boolean;
  rsaEncrypt(
    n: Uint8Array,
    e: Uint8Array,
    hash: string,
    label: Uint8Array | null,
    data: Uint8Array,
  ): ArrayBuffer;
  rsaDecrypt(
    der: Uint8Array,
    hash: string,
    label: Uint8Array | null,
    data: Uint8Array,
  ): ArrayBuffer;
  rsaGenerate(bits: number, exponent: Uint8Array): NativeRsaKey;
  /** {@link Keyed} */
  ecPkcs8(curve: string, der: Uint8Array): NativeEcKey;
  /** {@link Keyed} */
  ecSpki(curve: string, der: Uint8Array): Uint8Array;
  /** {@link Keyed} */
  ecPoint(curve: string, bytes: Uint8Array): Uint8Array;
  /** {@link Keyed} */
  ecJwk(curve: string, x: string | null, y: string | null, d: string | null): NativeEcKey;
  ecExport(
    curve: string,
    format: "pkcs8" | "spki",
    d: Uint8Array | null,
    point: Uint8Array,
  ): ArrayBuffer;
  /** {@link Keyed} */
  ecMembers(curve: string, d: Uint8Array | null, point: Uint8Array): Record<string, string>;
  ecSign(curve: string, hash: string, d: Uint8Array, data: Uint8Array): ArrayBuffer;
  ecVerify(
    curve: string,
    hash: string,
    point: Uint8Array,
    signature: Uint8Array,
    data: Uint8Array,
  ): boolean;
  ecDerive(curve: string, d: Uint8Array, point: Uint8Array): ArrayBuffer;
  ecGenerate(curve: string): NativeEcKey;
  /** {@link Keyed} */
  okpPkcs8(curve: OkpCurve, der: Uint8Array): Uint8Array;
  /** {@link Keyed} */
  okpSpki(curve: OkpCurve, der: Uint8Array): Uint8Array;
  /** {@link Keyed} */
  okpPublic(curve: OkpCurve, secret: Uint8Array): Uint8Array;
  okpExport(curve: OkpCurve, format: "pkcs8" | "spki", bytes: Uint8Array): ArrayBuffer;
  okpGenerate(curve: OkpCurve): Uint8Array;
  edSign(secret: Uint8Array, data: Uint8Array): ArrayBuffer;
  edVerify(x: Uint8Array, signature: Uint8Array, data: Uint8Array): boolean;
  xDerive(secret: Uint8Array, x: Uint8Array): ArrayBuffer;
  /** {@link Keyed} */
  latticeSeed(name: string, seed: Uint8Array): Uint8Array;
  /** {@link Keyed} */
  latticeRaw(name: string, bytes: Uint8Array): Uint8Array;
  /** {@link Keyed} */
  latticeSpki(name: string, der: Uint8Array): Uint8Array;
  /** {@link Keyed} */
  latticePkcs8(name: string, der: Uint8Array): Uint8Array;
  latticeExport(name: string, format: "pkcs8" | "spki", bytes: Uint8Array): ArrayBuffer;
  /** {@link Keyed} */
  latticeSign(name: string, seed: Uint8Array, context: Uint8Array, data: Uint8Array): ArrayBuffer;
  /** {@link Keyed} */
  latticeVerify(
    name: string,
    pub: Uint8Array,
    context: Uint8Array,
    data: Uint8Array,
    signature: Uint8Array,
  ): boolean;
  /** {@link Keyed} */
  latticeEncapsulate(name: string, pub: Uint8Array): NativeEncapsulated;
  /** {@link Keyed} */
  latticeDecapsulate(name: string, seed: Uint8Array, ciphertext: Uint8Array): ArrayBuffer;
}

/** {@link Keyed} */
export interface NativeEncapsulated {
  sharedKey: Uint8Array;
  ciphertext: Uint8Array;
}

export type OkpCurve = "Ed25519" | "X25519";

/** {@link Keyed} */
export interface NativeRsaKey {
  der: Uint8Array;
  n: Uint8Array;
  e: Uint8Array;
}

/** {@link Keyed} */
export interface NativeEcKey {
  d: Uint8Array | null;
  point: Uint8Array;
}

/** {@link Computed} */
export interface Natives {
  clock: NativeClock;
  random: NativeRandom;
  run: NativeRun;
  context: NativeContext;
  text: NativeText;
  url: NativeUrl;
  crypto: NativeCrypto;
  intl: IntlNatives;
  shim: NativeShim;
  module: NativeModule;
}

/** {@link Computed} */
export interface NativeModule {
  /** {@link Import} {@link Await} */
  evaluate(file: string): Record<string, unknown>;
}

/** {@link Recorded} */
export interface ScriptEntry {
  /** {@link Spelled} */
  run(name: string, args: unknown): Promise<string>;
  /** {@link Recorded} {@link Spelled} */
  describe(): string;
  /** {@link Spelled} */
  spelled(value: unknown): string;
  /** {@link Forged} */
  decoded(text: string): unknown;
  /** {@link Embedded} */
  refused(message: string, data: EmbeddedData): unknown;
  /** {@link Recorded} */
  commitTs: unknown;
}

declare global {
  var __port: NativePort | undefined;
  var __native: Natives | undefined;
  var __script: ScriptEntry | undefined;
}

/** {@link Installed} */
export class Engine {
  readonly port: Ported;
  readonly natives: Natives;

  constructor() {
    const { __port: port, __native: natives } = globalThis;
    if (port === undefined || natives === undefined) {
      throw new TypeError("The device pack runs only inside the engine.");
    }
    this.port = new Ported(port);
    this.natives = natives;
    delete globalThis.__port;
    delete globalThis.__native;
  }
}
