import { TurboModuleRegistry, type TurboModule } from "react-native";
import type { UnsafeObject } from "react-native/Libraries/Types/CodegenTypes";

/**
 * The pure C++ TurboModule over the host library's C ABI (`cpp/NativeConvexEmbedded.cpp`). A
 * store is named by the number `open` answers; every promise settles through the JavaScript call
 * invoker, from whichever thread finished the work.
 */
export interface Spec extends TurboModule {
  /**
   * Admits the library for the package's contracts `bridge`, `wire` and `storage`; throws its
   * `EMBEDDED_RUNTIME` failure when it was built from another package.
   */
  admit(bridge: string, wire: string, storage: string): void;
  /**
   * Opens the store at `path`. `performer` is `{ effects }`: `effects(reply)` is handed each turn's
   * reply, an `ArrayBuffer` of every effect the platform does not perform itself (a token
   * provider's read among them), on the JavaScript thread, in the order the core released them.
   * `keychainAccessGroup` names the Keychain access group the store's slots are read and filled in
   * on iOS, null for the application's default; Android ignores it.
   */
  open(
    path: string,
    selectorKey: string,
    defaultIdentityKey: string,
    performer: UnsafeObject,
    keychainAccessGroup: string | null,
  ): Promise<number>;
  /**
   * Deletes the store at `path`, refused while a store holds it open, then the slot of its key, in
   * the access group `keychainAccessGroup` as `open` names it, so the next `open` fills a fresh one.
   */
  remove(path: string, keychainAccessGroup: string | null): Promise<void>;
  /** Posts the core's thread the encoded calls in `request`, a `Uint8Array`; settles an `ArrayBuffer`. */
  call(handle: number, request: UnsafeObject): Promise<UnsafeObject>;
  /** Queues the core inputs `inputs`, a `Uint8Array` of each encoded in turn; throws once the store ended. */
  give(handle: number, inputs: UnsafeObject): void;
  /** `[docs, marks, nested, nestedMarks]` of a page's rows (`Rows.built`); throws the walk's refusal. */
  docs(names: string, rows: UnsafeObject, commitTs: UnsafeObject): UnsafeObject;
  /**
   * `[value, spots]` of one encoded value, a call's result or a watch's answer or puts, each string
   * beginning `http` and holding `marker` a spot of three items; throws the walk's refusal.
   */
  value(encoded: UnsafeObject, commitTs: UnsafeObject, marker: string): UnsafeObject;
  /**
   * Places the device pack the application's build put beside its JavaScript bundle in the
   * directory `dir`, a path as `open` takes one, on a thread of the library's, each section
   * verified once: `manifest` is the manifest's file there, and ICU's section, named `icu`, is the
   * data the package ships in the application. Settles the placed manifest's path, which the core
   * installs.
   */
  place(dir: string, manifest: string, icu: string): Promise<string>;
  /** The path `path` names, a path as `open` takes one, its parent directory made. */
  resolve(path: string): string;
  /** Fills the bytes `view`, a `Uint8Array`, from the system's random source. */
  random(view: UnsafeObject): void;
  exportFile(
    handle: number,
    key: string,
    op: number,
    size: number,
    contentType: string | null,
  ): Promise<string | null>;
  releaseFile(handle: number, url: string): void;
  /**
   * The core's `advertise` (docs/spec/sync/peers.yaml, Advertised), which only Android performs:
   * the platform's DNS-SD announces the store's endpoint, the 32-byte `key` at `port`, and browses
   * for the keys wanted. What it finds reaches the core as its own inputs.
   */
  advertise(handle: number, key: UnsafeObject, port: number): void;
  /** The core's `browse`: the keys of `add` are wanted and those of `drop` no more, 32 bytes each. */
  browse(handle: number, add: UnsafeObject, drop: UnsafeObject): void;
  /** The core's `unlisten`: the advertisement and the browse end. */
  unadvertise(handle: number): void;
  importBlob(
    handle: number,
    blobId: string,
    offset: number,
    size: number,
    op: number,
    chunk: number,
  ): Promise<void>;
  exportBlob(handle: number, key: string, op: number, size: number): Promise<UnsafeObject | null>;
  close(handle: number): Promise<void>;
  /** The process's memory now and at its peak, for the diagnostics' reports. */
  memory(): UnsafeObject;
  /** Diagnostics build: stops every socket handing the core a frame until `resume`. */
  hold(): void;
  resume(): void;
}

export default TurboModuleRegistry.get<Spec>("NativeConvexEmbedded");
