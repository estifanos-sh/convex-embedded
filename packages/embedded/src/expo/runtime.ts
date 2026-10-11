import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { EmbeddedError, EmbeddedInvariantError, storageError } from "../lib/error";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { Host } from "../storage/host";
import { NativeStore } from "../storage/native";
import { Store } from "../storage/store";
import { ExpoBlobs } from "./blobs";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID, CURRENT_WIRE_CONTRACT_ID } from "./contract";
import { ExpoBinding } from "./store";
import { NativeDialer } from "./dialer";
import { ExpoTransfer } from "./transfer";
import { JsiDecoder, type NativeRows } from "./decoder";
/** A reply as the module hands it over: an `ArrayBuffer` over the library's buffer. */
export type NativeReply = Uint8Array | ArrayBuffer;

export interface NativeStoreObject {
  call(request: Uint8Array): Promise<NativeReply>;
  /** A call the store answers on the calling thread, as a sync-mode call is answered. */
  callSync(request: Uint8Array): NativeReply;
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
   * Writes the bytes of the file `key` names to a file of the store's own cache directory,
   * answering its `file://` URL, or `null` when the store holds no bytes for it.
   */
  exportFile(key: string, contentType: string | null): Promise<string | null>;
  /** Removes a file `exportFile` wrote. */
  releaseFile(url: string): void;
  /**
   * Appends the `size` bytes at `offset` of React Native's blob `blobId` to the store's `stage`,
   * resolved from its blob module in pieces of `chunk` bytes, the last one shorter. Android
   * answers the text of the refusal when the Java heap cannot hold a piece's copy.
   */
  importBlob(
    blobId: string,
    offset: number,
    size: number,
    stage: number,
    chunk: number,
  ): Promise<string | null | undefined>;
  /**
   * Hands React Native's blob module the bytes of the file `key` names, answering the blob's id
   * and size, or `null` when the store holds no bytes for it. Android answers `refused` with the
   * refusal's text instead when the Java heap cannot hold the file's bytes.
   */
  exportBlob(key: string): Promise<{ blobId: string; size: number } | { refused: string } | null>;
  /**
   * POSTs the `size` bytes the store's `content` holds to `uploadUrl`, read a chunk at a time,
   * answering the response's status and body.
   */
  upload(
    uploadUrl: string,
    contentType: string | null,
    content: number,
    size: number,
  ): Promise<{ status: number; body: string }>;
  /**
   * Appends the body `url` answers to the store's `stage` in pieces of exactly `chunk` bytes, the
   * last one shorter, as it arrives; answers the status.
   */
  download(url: string, stage: number, chunk: number): Promise<number>;
  /** Cancels every upload and download in flight. */
  abortTransfers(): void;
  close(): Promise<void>;
  release(): void;
}

export interface NativeModule {
  bridgeContractId(): string;
  storageBindingContractId(): string;
  wireContractId(): string;
  open(path: string, selectorKey: string, defaultIdentityKey: string): Promise<NativeStoreObject>;
  delete(path: string): Promise<void>;
  /** Sets `docs` on `target`: the JSI row builder (`cpp/ConvexEmbeddedRows.cpp`, `JsiDecoder`). */
  rows(target: Partial<NativeRows>): void;
}

const CONTRACTS = [
  ["bridgeContractId", CURRENT_MOBILE_BRIDGE_CONTRACT_ID, "bridge"],
  ["wireContractId", CURRENT_WIRE_CONTRACT_ID, "runtime"],
  ["storageBindingContractId", CURRENT_STORAGE_BINDING_CONTRACT_ID, "storage"],
] as const;

/** The linked native module, admitted only once it has proved it was built from this package. */
export class ExpoRuntime {
  private readonly rows: JsiDecoder;

  private constructor(private readonly native: NativeModule) {
    const target: Partial<NativeRows> = {};
    native.rows(target);
    const { docs } = target;
    if (docs === undefined) throw new EmbeddedInvariantError("the module installed no row builder");
    this.rows = new JsiDecoder({ docs });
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
      return new Store(
        new NativeStore(
          new ExpoBinding(native, host),
          host,
          new ExpoTransfer(native),
          new NativeDialer(native),
          this.rows,
          new ExpoBlobs(native),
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
