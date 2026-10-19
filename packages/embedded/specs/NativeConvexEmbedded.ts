import { TurboModuleRegistry, type TurboModule } from "react-native";
import type { UnsafeObject } from "react-native/Libraries/Types/CodegenTypes";

/**
 * The pure C++ TurboModule over the mobile library's C ABI (`cpp/NativeConvexEmbedded.cpp`). A
 * store is named by the number `open` answers; every promise settles through the JavaScript call
 * invoker, from whichever thread finished the work.
 */
export interface Spec extends TurboModule {
  bridgeContractId(): string;
  wireContractId(): string;
  storageBindingContractId(): string;
  open(path: string, selectorKey: string, defaultIdentityKey: string): Promise<number>;
  remove(path: string): Promise<void>;
  /** Posts the core's thread the encoded calls in `request`, a `Uint8Array`; settles an `ArrayBuffer`. */
  call(handle: number, request: UnsafeObject): Promise<UnsafeObject>;
  /** `[docs, marks, nested, nestedMarks]` of a page's rows (`Rows.built`); throws the walk's refusal. */
  docs(names: string, rows: UnsafeObject, commitTs: UnsafeObject): UnsafeObject;
  /** The installed ICU data as `file`, `offset` and `length`, one to a line. */
  icu(): string;
  /** Fills the bytes `view`, a `Uint8Array`, from the system's random source. */
  random(view: UnsafeObject): void;
  socketOpen(handle: number, id: number, url: string, headers: UnsafeObject): Promise<void>;
  socketGone(handle: number, id: number): Promise<string>;
  socketSend(handle: number, id: number, message: string): void;
  socketClose(handle: number, id: number, code: number, reason: string): void;
  exportFile(
    handle: number,
    key: string,
    op: number,
    size: number,
    contentType: string | null,
  ): Promise<string | null>;
  releaseFile(handle: number, url: string): void;
  importBlob(
    handle: number,
    blobId: string,
    offset: number,
    size: number,
    op: number,
    chunk: number,
  ): Promise<void>;
  exportBlob(handle: number, key: string, op: number, size: number): Promise<UnsafeObject | null>;
  upload(
    handle: number,
    uploadUrl: string,
    contentType: string | null,
    op: number,
    size: number,
  ): Promise<UnsafeObject>;
  download(handle: number, url: string, op: number, chunk: number): Promise<number>;
  abortDownloads(handle: number): void;
  close(handle: number): Promise<void>;
  /** The process's memory now and at its peak, for the diagnostics' reports. */
  memory(): UnsafeObject;
  /** Diagnostics build: stops every socket handing the core a frame until `resume`. */
  hold(): void;
  resume(): void;
}

export default TurboModuleRegistry.get<Spec>("NativeConvexEmbedded");
