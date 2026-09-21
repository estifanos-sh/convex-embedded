import { storageError } from "../lib/error";
import { NativeStore, type NativeBinding } from "../storage/native";
import type { RemoteTransportIngress } from "../storage/types";

/** What the WASM artifact exports beyond the flat store: the resident remote actor's transport. */
export interface WasmBinding extends NativeBinding {
  remoteRun?(): Promise<void>;
  remoteTransportClosed?(reason: string): void;
  remoteTransportFrame?(message: string): boolean;
  remoteTransportWake?(): void;
}

export interface WasmArtifactStore {
  open(name: string, selectorKey?: string, defaultIdentityKey?: string): Promise<WasmBinding>;
}

/** The port over the WASM artifact, plus the transport the browser drives its remote actor with. */
export class WasmStore extends NativeStore {
  readonly remoteIngress: RemoteTransportIngress | undefined;
  readonly remoteRun: (() => Promise<void>) | undefined;

  private constructor(inner: WasmBinding) {
    super(inner);
    this.remoteRun = inner.remoteRun?.bind(inner);
    const closed = inner.remoteTransportClosed?.bind(inner);
    const frame = inner.remoteTransportFrame?.bind(inner);
    const wake = inner.remoteTransportWake?.bind(inner);
    this.remoteIngress = closed && frame && wake ? { closed, frame, wake } : undefined;
  }

  static override async open(
    Store: WasmArtifactStore,
    name: string,
    selectorKey?: string,
    defaultIdentityKey?: string,
  ): Promise<WasmStore> {
    try {
      return new WasmStore(await Store.open(name, selectorKey, defaultIdentityKey));
    } catch (error) {
      throw storageError(error);
    }
  }
}
