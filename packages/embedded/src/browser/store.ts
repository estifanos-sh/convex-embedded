import { StoreAdapter, type StoreBinding } from "../storage/binding";
import type { RemoteTransportIngress } from "../storage/types";
import { normalizeStorageError } from "../lib/error";

interface WasmStoreBinding extends StoreBinding {
  mergeFieldAuthorExecute(
    request: BrowserFieldAuthorRequest,
    plan: string,
  ): BrowserNativeFieldExecution;
  remoteRun?(): Promise<void>;
  remoteTransportClosed?(reason: string): void;
  remoteTransportFrame?(message: string): boolean;
  remoteTransportWake?(): void;
}

export interface BrowserNativeToken {
  bytes: Uint8Array;
  key: string;
}

export interface BrowserNativeFieldExecution {
  groupId: BrowserNativeToken;
  result: unknown;
  update: Uint8Array;
}

export interface BrowserFieldAuthorRequest {
  table: string;
  rowId: string;
  field: string;
  kind: "count" | "doc" | "set" | "text";
}

export interface WasmStoreOptions {
  selectorKey?: string;
  defaultIdentityKey?: string;
}

export class WasmStore extends StoreAdapter {
  readonly remoteIngress: RemoteTransportIngress | undefined;

  readonly remoteRun: (() => Promise<void>) | undefined;

  private readonly innerBinding: WasmStoreBinding;

  private constructor(inner: WasmStoreBinding) {
    super(inner);
    this.innerBinding = inner;
    this.remoteRun = inner.remoteRun ? async () => await inner.remoteRun!() : undefined;
    this.remoteIngress =
      inner.remoteTransportFrame && inner.remoteTransportClosed && inner.remoteTransportWake
        ? {
            closed: (reason) => inner.remoteTransportClosed!(reason),
            frame: (message) => inner.remoteTransportFrame!(message),
            wake: () => inner.remoteTransportWake!(),
          }
        : undefined;
  }

  mergeFieldAuthorExecute(
    request: BrowserFieldAuthorRequest,
    plan: string,
  ): BrowserNativeFieldExecution {
    const executed = this.innerBinding.mergeFieldAuthorExecute(request, plan);
    return {
      groupId: {
        bytes: Uint8Array.from(executed.groupId.bytes),
        key: executed.groupId.key,
      },
      result: structuredClone(executed.result),
      update: Uint8Array.from(executed.update),
    };
  }

  static async openWith(
    Store: { open(name: string, selectorKey?: string, defaultIdentityKey?: string): unknown },
    name: string,
    options: WasmStoreOptions = {},
  ): Promise<WasmStore> {
    try {
      return new WasmStore(
        (await Store.open(
          name,
          options.selectorKey,
          options.defaultIdentityKey,
        )) as WasmStoreBinding,
      );
    } catch (error) {
      throw normalizeStorageError(error);
    }
  }
}
