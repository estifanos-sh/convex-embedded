/**
 * What the engine (`crates/script`) defines on the global object before a pack's entry module
 * runs, and the entry the pack defines back. The pack takes `__port` and `__native` and deletes
 * them from the global object before any application module runs, so only the shim reaches them.
 */

/** The handler port's engine half: each operation a number, its argument a Convex value. */
export interface EnginePort {
  /**
   * Answers from the run's version at once; the promise settles once the jobs queued before it
   * have run, as Convex settles a run's async syscalls in one batch after its microtasks drain.
   */
  read(op: number, argument: unknown): Promise<unknown>;
  /** Stages a write, its promise settled as a read's. */
  write(op: number, argument: unknown): Promise<unknown>;
  /** Answers synchronously, the value itself, for Convex's synchronous syscalls. */
  sync(op: number, argument: unknown): unknown;
  /** Work the core performs and answers later: the promise settles when it does. */
  effect(op: number, argument: unknown): Promise<unknown>;
}

/** `__native.clock`: the run's `performance` clock. */
export interface NativeClock {
  now(): number;
  origin(): number;
}

/** `__native.random`: draws from the run's seeded generator. */
export interface NativeRandom {
  bytes(count: number): ArrayBuffer;
  uuid(): string;
}

/** `__native.run`: the run whose JavaScript is on the stack. */
export interface NativeRun {
  kind(): "query" | "mutation" | "action";
  /**
   * Ends the run with `message` as its failure's whole text, past every catch: Convex's
   * `throwUncatchableDeveloperError`.
   */
  fail(message: string): never;
  /** Whether `value` is a `Proxy`, which V8's serializer refuses and JavaScript cannot see. */
  proxy(value: unknown): boolean;
}

/** `__native.context`: the continuation data `AsyncLocalStorage` keeps across awaits. */
export interface NativeContext {
  /** The value the slot holds for the code on the stack. */
  get(): unknown;
  /** Holds `value` for the code on the stack and every promise job it makes. */
  set(value: unknown): void;
}

/** What `NativeText.into` encodes into a buffer of a given space. */
export interface EncodedInto {
  bytes: Uint8Array;
  /** UTF-16 units read. */
  read: number;
  written: number;
}

/** `__native.text`: text encodings, as Convex's `textEncoder/*`, `atob` and `btoa` ops. */
export interface NativeText {
  /** The string's UTF-8, its lone surrogates U+FFFD. */
  encode(text: string): Uint8Array;
  into(text: string, space: number): EncodedInto;
  /** The encoding's lowercased name, or `null` for a label none answers to. */
  label(label: string): string | null;
  /** The bytes decoded whole; a `TypeError` where a fatal decode meets malformed input. */
  decode(bytes: Uint8Array, encoding: string, fatal: boolean, ignoreBOM: boolean): string;
  /** An object holding a streaming decoder, dropped with it. */
  decoder(encoding: string, fatal: boolean, ignoreBOM: boolean): object;
  /** The bytes through a held decoder, which keeps an incomplete tail while `stream`. */
  stream(bytes: Uint8Array, decoder: object, stream: boolean): string;
  atob(encoded: string): { decoded?: string; error?: string };
  btoa(text: string): { encoded?: string; error?: string };
}

/** A parsed URL's parts, as the URL Standard's getters answer them and Convex's `url/getUrlInfo`. */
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

/** The part of a URL `NativeUrl.update` sets, one of Convex's `url/updateUrlInfo` updates. */
export type UrlPart =
  | "hash"
  | "hostname"
  | "href"
  | "password"
  | "protocol"
  | "port"
  | "pathname"
  | "search"
  | "searchParams"
  | "username";

/** `__native.url`: URL parsing by the `url` crate, as Convex's runtime parses. */
export interface NativeUrl {
  /** `url` against `base`; a `TypeError` `Invalid URL: '...'` when either does not parse. */
  parse(url: string, base: string | null): UrlParts;
  /** `href` with one part set by its setter, `searchParams` to the pairs given. */
  update(href: string, part: UrlPart, value: string | Array<[string, string]>): UrlParts;
  /** An `application/x-www-form-urlencoded` string's pairs, nothing stripped. */
  pairs(query: string): Array<[string, string]>;
  /** `pairs` serialized as `application/x-www-form-urlencoded`. */
  serialize(pairs: Array<[string, string]>): string;
  /** A content type's essence and `boundary` parameter, or `null` when it does not parse. */
  mime(contentType: string): { essence: string; boundary: string | null } | null;
  /**
   * A `multipart/form-data` body's entries, parsed as Convex's `form/parseMultiPart` parses
   * (`multer`); an `Error` with Convex's text for a body or boundary it refuses.
   */
  multipart(
    contentType: string,
    bytes: Uint8Array,
  ): Array<{
    name: string;
    text: string | null;
    file: { contentType: string | null; fileName: string | null; data: ArrayBuffer } | null;
  }>;
}

/** `__native.crypto`: Web Crypto's algorithms. */
export interface NativeCrypto {
  /** Throws Convex's refusal of cryptographic randomness unless the run is an action's. */
  entropy(): void;
  /** `count` bytes of the system's entropy, refused as `entropy` refuses. */
  random(count: number): Uint8Array;
  /** Base64url text as Convex decodes a JWK member (padding and trailing bits forgiven), or `null`. */
  decode(text: string): Uint8Array | null;
  /** Unpadded base64url. */
  encode(bytes: Uint8Array): string;
  digest(hash: string, data: Uint8Array): ArrayBuffer;
  hmac(hash: string, secret: Uint8Array, data: Uint8Array): ArrayBuffer;
  hmacVerify(hash: string, secret: Uint8Array, data: Uint8Array, signature: Uint8Array): boolean;
  cbc(encrypt: boolean, secret: Uint8Array, iv: Uint8Array, data: Uint8Array): ArrayBuffer;
  /** AES-CTR whose counter's low `length` bits increment and wrap. */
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
  /** A private key from its PKCS #8 `PrivateKeyInfo`. */
  rsaPkcs8(der: Uint8Array): NativeRsaKey;
  /** A public key from its `SubjectPublicKeyInfo`. */
  rsaSpki(der: Uint8Array): NativeRsaKey;
  /**
   * A private key from a JWK's base64url `n`, `e` and `d`, and its `p`, `q`, `dp`, `dq` and `qi`
   * all given or all `null`.
   */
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
  /** A public key from a JWK's base64url `n` and `e`. */
  rsaPublic(n: string, e: string): NativeRsaKey;
  /** A private key's JWK members `n` through `qi`, base64url. */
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
  /** An EC private key from its PKCS #8 `PrivateKeyInfo`, on `curve`. */
  ecPkcs8(curve: string, der: Uint8Array): NativeEcKey;
  /** An EC public key's uncompressed point from its `SubjectPublicKeyInfo`, on `curve`. */
  ecSpki(curve: string, der: Uint8Array): Uint8Array;
  /** An uncompressed point from a SEC1 point, compressed or not. */
  ecPoint(curve: string, bytes: Uint8Array): Uint8Array;
  /** A key from a JWK's base64url coordinates and, for a private key, `d`. */
  ecJwk(curve: string, x: string | null, y: string | null, d: string | null): NativeEcKey;
  ecExport(
    curve: string,
    format: "pkcs8" | "spki",
    d: Uint8Array | null,
    point: Uint8Array,
  ): ArrayBuffer;
  /** A key's JWK `x`, `y` and, given its scalar, `d`, base64url. */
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
  /** An Ed25519 or X25519 private key's secret bytes from its PKCS #8 `PrivateKeyInfo`. */
  okpPkcs8(curve: OkpCurve, der: Uint8Array): Uint8Array;
  /** An Ed25519 or X25519 public key from its `SubjectPublicKeyInfo`. */
  okpSpki(curve: OkpCurve, der: Uint8Array): Uint8Array;
  /** The public key of a secret. */
  okpPublic(curve: OkpCurve, secret: Uint8Array): Uint8Array;
  okpExport(curve: OkpCurve, format: "pkcs8" | "spki", bytes: Uint8Array): ArrayBuffer;
  okpGenerate(curve: OkpCurve): Uint8Array;
  edSign(secret: Uint8Array, data: Uint8Array): ArrayBuffer;
  edVerify(x: Uint8Array, signature: Uint8Array, data: Uint8Array): boolean;
  xDerive(secret: Uint8Array, x: Uint8Array): ArrayBuffer;
}

export type OkpCurve = "Ed25519" | "X25519";

/** An RSA key: a private key's PKCS #1 `RSAPrivateKey` (empty for a public key), its modulus and exponent. */
export interface NativeRsaKey {
  der: Uint8Array;
  n: Uint8Array;
  e: Uint8Array;
}

/** An EC key: its scalar when private, and its uncompressed point. */
export interface NativeEcKey {
  d: Uint8Array | null;
  point: Uint8Array;
}

/** A WebAssembly value type, as V8's messages name it. */
export type WasmValueType = "i32" | "i64" | "f32" | "f64" | "v128" | "funcref" | "externref";

/** What the JS API calls an import's or an export's kind. */
export type WasmExternKind = "function" | "table" | "memory" | "global" | "tag";

/** A function's parameter and result types. */
export type WasmSignature = [WasmValueType[], WasmValueType[]];

/**
 * An import as `__native.wasm.imports` answers it: a function's signature, a global's value type
 * and mutability, a memory's limits in pages, a table's element type and limits.
 */
export type WasmImport =
  | [string, string, "function", WasmSignature]
  | [string, string, "global", [WasmValueType, boolean]]
  | [string, string, "memory", [number, number | null]]
  | [string, string, "table", ["anyfunc" | "externref", number, number | null]]
  | [string, string, "tag", unknown];

/**
 * A WebAssembly value as it crosses to the engine: a number for `i32`, `f32` and `f64`, a bigint
 * for `i64`, a function's handle for `funcref` and the shim's index of a value for `externref`,
 * `null` for a null reference.
 */
export type WasmPrimitive = number | bigint | null;

/** The shim's function a host function calls: the import's index, its arguments. */
export type WasmDispatch = (host: number, args: WasmPrimitive[]) => WasmPrimitive[];

/**
 * `__native.wasm`: WebAssembly run by wasmi (`src/native/wasm`). Each entity is a handle: a
 * module, an instance, a function, a memory, a table or a global.
 */
export interface NativeWasm {
  validate(bytes: ArrayBuffer | ArrayBufferView): boolean;
  /** The module's handle, or V8's text for why the bytes do not compile. */
  compile(bytes: ArrayBuffer | ArrayBufferView): number | string;
  imports(module: number): WasmImport[];
  exports(module: number): Array<[string, WasmExternKind]>;
  sections(module: number, name: string): ArrayBuffer[];
  /**
   * The instance's handle, or why it could not be made: a `"link"` failure names the import's
   * position, a `"segment"` one is an active segment out of bounds, a `"runtime"` one a trap of
   * the start function.
   */
  instantiate(
    module: number,
    imports: number[],
    dispatch: WasmDispatch,
  ): number | ["link", string, number] | ["segment", string] | ["runtime", string];
  /** Each export's name, kind and handle, in the module's order. */
  exported(instance: number): Array<[string, WasmExternKind, number]>;
  /** A function calling the shim's host function at `index`. */
  host(params: WasmValueType[], results: WasmValueType[], index: number): number;
  signature(func: number): WasmSignature;
  /** The function's index in the module that first exported it, its `name`. */
  name(func: number): number | null;
  /** The function's results, or the text of the trap that ended it. */
  call(func: number, args: WasmPrimitive[], dispatch: WasmDispatch): WasmPrimitive[] | string;
  memory(initial: number, maximum: number): number;
  buffer(memory: number): ArrayBuffer;
  /** The size in pages before, `-2` when that passes its maximum, `-1` when it cannot grow. */
  grow(memory: number, delta: number): number;
  pages(memory: number): number;
  table(
    element: "anyfunc" | "externref",
    initial: number,
    maximum: number,
    value: WasmPrimitive,
  ): number;
  element(table: number): "anyfunc" | "externref";
  length(table: number): number;
  get(table: number, index: number): WasmPrimitive;
  set(table: number, index: number, value: WasmPrimitive): void;
  /** The length before, or `-1` when it cannot grow so far. */
  extend(table: number, delta: number, value: WasmPrimitive): number;
  global(type: WasmValueType, mutable: boolean, value: WasmPrimitive): number;
  kind(global: number): [WasmValueType, boolean];
  read(global: number): WasmPrimitive;
  write(global: number, value: WasmPrimitive): void;
  /** Whether `buffer` is a memory's. */
  holds(buffer: unknown): boolean;
}

/** `__native`: what the engine computes in Rust, one object a module (`src/native`). */
export interface Natives {
  clock: NativeClock;
  random: NativeRandom;
  run: NativeRun;
  context: NativeContext;
  text: NativeText;
  url: NativeUrl;
  crypto: NativeCrypto;
  wasm: NativeWasm;
}

/** `__script`: how the engine enters the pack. */
export interface ScriptEntry {
  run(name: string, args: unknown): unknown;
  /** Convex's text for a returned value the engine could not encode as a Convex value. */
  invalid(value: unknown): string;
  /** The object the engine builds a pending commit timestamp as. */
  commitTs: unknown;
}

declare global {
  var __port: EnginePort | undefined;
  var __native: Natives | undefined;
  var __script: ScriptEntry | undefined;
}

/** The engine's globals, taken once and deleted from the global object. */
export class Engine {
  readonly port: EnginePort;
  readonly natives: Natives;

  constructor() {
    const { __port: port, __native: natives } = globalThis;
    if (port === undefined || natives === undefined) {
      throw new TypeError("The device pack runs only inside the engine.");
    }
    this.port = port;
    this.natives = natives;
    delete globalThis.__port;
    delete globalThis.__native;
  }
}
