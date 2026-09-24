import { storageError } from "../lib/error";
import { NativeStore, type NativeBinding, type NativeRemote } from "../storage/native";
import type { RemoteTransportIngress } from "../storage/types";

/** What the WASM artifact's remote receiver adds: the resident actor and its transport ingress. */
export interface WasmRemote extends NativeRemote {
  run?(): Promise<void>;
  transportClosed?(reason: string): void;
  transportFrame?(message: string): boolean;
  transportWake?(): void;
}

export interface WasmBinding extends NativeBinding {
  remote(): WasmRemote;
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
    const remote = inner.remote();
    this.remoteRun = remote.run?.bind(remote);
    const closed = remote.transportClosed?.bind(remote);
    const frame = remote.transportFrame?.bind(remote);
    const wake = remote.transportWake?.bind(remote);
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
