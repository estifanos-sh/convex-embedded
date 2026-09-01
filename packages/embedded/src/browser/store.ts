import { StoreAdapter, type StoreBinding } from "../storage/binding";
import type { RemoteTransportIngress } from "../storage/types";
import { normalizeStorageError } from "../lib/error";

/**
 * The wasm artifact's own additions to the raw binding: socket ingress into the remote actor's
 * Rust-owned channel, which only a build carrying that actor declares.
 */
interface WasmStoreBinding extends StoreBinding {
  remoteTransportClosed?(reason: string): void;
  remoteTransportFrame?(message: string): boolean;
  remoteTransportWake?(): void;
}

/**
 * Options for opening the browser embedded store adapter.
 *
 * @internal
 */
export interface WasmStoreOptions {
  selectorKey?: string;
  defaultIdentityKey?: string;
}

/**
 * JavaScript adapter around the raw napi-rs WASM storage binding.
 *
 * @internal
 */
export class WasmStore extends StoreAdapter {
  /**
   * Socket ingress into the remote actor's own channel, absent on an artifact without remote
   * support. It stays off the shared storage surface: nothing but the browser worker's websocket
   * bridge feeds it, and no other runtime has an actor to feed.
   */
  readonly remoteIngress: RemoteTransportIngress | undefined;

  private constructor(inner: WasmStoreBinding) {
    super(inner);
    this.remoteIngress =
      inner.remoteTransportFrame && inner.remoteTransportClosed && inner.remoteTransportWake
        ? {
            closed: (reason) => inner.remoteTransportClosed!(reason),
            frame: (message) => inner.remoteTransportFrame!(message),
            wake: () => inner.remoteTransportWake!(),
          }
        : undefined;
  }

  /**
   * Opens a browser store using the loaded napi-rs WASM `Store` export.
   *
   * @internal
   */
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
