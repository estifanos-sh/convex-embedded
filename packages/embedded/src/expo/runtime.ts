import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedError, EmbeddedInvariantError, storageError } from "../lib/error";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { Host } from "../storage/host";
import { NativeStore } from "../storage/native";
import { Store } from "../storage/store";
import { ExpoBlobs } from "./blobs";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID, CURRENT_WIRE_CONTRACT_ID } from "./contract";
import { ExpoBinding } from "./store";
import type { NativeCalls } from "./loop";
import { NativeDialer } from "./dialer";
import { ExpoTransfer } from "./transfer";
import { JsiDecoder, type NativeRows } from "./decoder";

export interface NativeStoreObject {
  /** The library's handle of the store, which the JSI calls (`NativeCalls`) name it by. */
  handle(): number;
  clockRead(): number;
  /**
   * Opens the replication client's socket `id`, resolving once it is open; the module hands each
   * frame it reads to the client itself, reading the next only once the client took it.
   */
  socketOpen(id: number, url: string, headers: Record<string, string>): Promise<void>;
  /** Resolves with why the socket `id` ended, once it has. */
  socketGone(id: number): Promise<string>;
  socketSend(id: number, message: string): void;
  socketClose(id: number, code: number, reason: string): void;
  /**
   * Writes the `size` bytes the transfer `op` reads, the file `key` names, to a file of the store's
   * own cache directory, answering its `file://` URL, or `null` when the store no longer holds
   * them all.
   */
  exportFile(
    key: string,
    op: number,
    size: number,
    contentType: string | null,
  ): Promise<string | null>;
  /** Removes a file `exportFile` wrote. */
  releaseFile(url: string): void;
  /**
   * Appends the `size` bytes at `offset` of React Native's blob `blobId` to the stage the
   * transfer `op` fills, read in place from its blob module in pieces of `chunk` bytes, the last
   * one shorter.
   */
  importBlob(
    blobId: string,
    offset: number,
    size: number,
    op: number,
    chunk: number,
  ): Promise<void>;
  /**
   * Hands React Native's blob module the `size` bytes the transfer `op` reads, the file `key`
   * names, answering the blob's id and size, or `null` when the store no longer holds them all.
   * Android answers `refused` with the refusal's text instead when the Java heap cannot hold the
   * file's bytes.
   */
  exportBlob(
    key: string,
    op: number,
    size: number,
  ): Promise<{ blobId: string; size: number } | { refused: string } | null>;
  /**
   * POSTs the `size` bytes the POST `op` sends to `uploadUrl`, read a chunk at a time, answering
   * the response's status and body. Nothing but its answer ends it.
   */
  upload(
    uploadUrl: string,
    contentType: string | null,
    op: number,
    size: number,
  ): Promise<{ status: number; body: string }>;
  /**
   * Appends the body `url` answers to the stage the read `op` fills in pieces of exactly `chunk`
   * bytes, the last one shorter, as it arrives; answers the status.
   */
  download(url: string, op: number, chunk: number): Promise<number>;
  /** Cancels every download in flight. */
  abortDownloads(): void;
  close(): Promise<void>;
  release(): void;
}

export interface NativeModule {
  bridgeContractId(): string;
  storageBindingContractId(): string;
  wireContractId(): string;
  open(path: string, selectorKey: string, defaultIdentityKey: string): Promise<NativeStoreObject>;
  delete(path: string): Promise<void>;
  /**
   * Sets the module's JSI host functions on `target`: `docs`, the row builder
   * (`cpp/ConvexEmbeddedRows.cpp`, `JsiDecoder`), and `call` and `callSync`, the store's calls
   * (`cpp/ConvexEmbeddedCalls.cpp`, `NativeCalls`).
   */
  install(target: Partial<NativeRows & NativeCalls>): void;
}

const CONTRACTS = [
  ["bridgeContractId", CURRENT_MOBILE_BRIDGE_CONTRACT_ID, "bridge"],
  ["wireContractId", CURRENT_WIRE_CONTRACT_ID, "runtime"],
  ["storageBindingContractId", CURRENT_STORAGE_BINDING_CONTRACT_ID, "storage"],
] as const;

/** The linked native module, admitted only once it has proved it was built from this package. */
export class ExpoRuntime {
  private readonly rows: JsiDecoder;
  private readonly calls: NativeCalls;

  private constructor(private readonly native: NativeModule) {
    const target: Partial<NativeRows & NativeCalls> = {};
    native.install(target);
    const { docs, call, callSync } = target;
    if (docs === undefined) throw new EmbeddedInvariantError("the module installed no row builder");
    if (call === undefined || callSync === undefined)
      throw new EmbeddedInvariantError("the module installed no calls");
    this.rows = new JsiDecoder({ docs });
    this.calls = { call, callSync };
  }

  static open(native: NativeModule | null): ExpoRuntime {
    if (!native) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        [
          "Convex Embedded native storage is not linked into this application.",
          "Expo Go cannot load custom native modules; use an Expo development build or a release build.",
          "After installing @estifanos-sh/convex-embedded, rebuild the native application so Expo autolinking can include it.",
        ].join(" "),
      );
    }
    for (const [name, expected, part] of CONTRACTS) {
      if (contractId(native, name) !== expected) {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          `Convex Embedded native ${part} does not match this JavaScript package. Rebuild the native application.`,
        );
      }
    }
    return new ExpoRuntime(native);
  }

  /** Deletes the store at `path`, refused while a store holds it open. */
  async delete(path: string): Promise<void> {
    try {
      await this.native.delete(path);
    } catch (error) {
      throw storageError(error);
    }
  }

  async store(path: string): Promise<Store<NativeStore>> {
    try {
      const host = new Host();
      const native = await this.native.open(path, path, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY);
      const binding = new ExpoBinding(native, this.calls, host);
      return new Store(
        new NativeStore(
          binding,
          host,
          new ExpoTransfer(native),
          new NativeDialer(native),
          this.rows,
          binding.client,
          binding.lifecycle,
          binding.watches,
          binding.calls,
          binding.schedule,
          binding.functions,
          binding.files,
          binding.installs,
          new ExpoBlobs(native, binding.files),
        ),
      );
    } catch (error) {
      throw storageError(error);
    }
  }
}

function contractId(native: NativeModule, name: (typeof CONTRACTS)[number][0]): string {
  const read = native[name];
  if (typeof read !== "function") {
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      `Convex Embedded native module is missing ${name}(). Rebuild the native application after installing this package.`,
    );
  }
  return read.call(native);
}
