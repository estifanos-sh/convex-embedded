import { StoreAdapter, type StoreBinding } from "../storage/binding";
import type { RemoteTransportIngress } from "../storage/types";
import { normalizeStorageError } from "../lib/error";

interface WasmStoreBinding extends StoreBinding {
  remoteRun?(): Promise<void>;
  remoteTransportClosed?(reason: string): void;
  remoteTransportFrame?(message: string): boolean;
  remoteTransportWake?(): void;
}

export interface WasmStoreOptions {
  selectorKey?: string;
  defaultIdentityKey?: string;
}

export class WasmStore extends StoreAdapter {
  readonly remoteIngress: RemoteTransportIngress | undefined;

  readonly remoteRun: (() => Promise<void>) | undefined;

  private constructor(inner: WasmStoreBinding) {
    super(inner);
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
