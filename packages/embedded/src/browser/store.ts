import { EmbeddedInvariantError, storageError } from "../lib/error";
import { Host } from "../storage/host";
import { AddonTransport, type NativeArtifactStore, NativeStore } from "../storage/native";
import type { Dialer } from "../storage/socket";
import type { Transfer } from "../storage/transfer";
import type { RemoteTransportIngress } from "../storage/types";
import { ScriptDecoder } from "../storage/decoder";
import { WasmAddon } from "./addon";

/** The port over the WASM artifact, whose remote actor runs on this worker's calls into it. */
export class WasmStore extends NativeStore {
  override readonly remoteIngress: RemoteTransportIngress;
  override readonly remoteRun: () => Promise<void>;
  /** Hands `owing` each maintenance step any commit of the store owes, in frames. */
  readonly due: (owing: (frames: number) => void) => void;

  private constructor(addon: WasmAddon, host: Host, transfer: Transfer, dialer: Dialer) {
    super(AddonTransport.open(addon, host), host, transfer, dialer, new ScriptDecoder());
    this.remoteRun = () => addon.remoteRun();
    this.due = (owing) => addon.due(owing);
    this.remoteIngress = {
      closed: (socket, reason) => addon.transportClosed(socket, reason),
      frame: (socket, message) => addon.transportFrame(socket, message),
      retry: () => addon.transportRetry(),
      // The module takes each one synchronously, so every one given has reached the actor.
      settled: () => Promise.resolve(),
    };
  }

  static override async open(
    Store: NativeArtifactStore,
    transfer: Transfer,
    dialer: Dialer,
    name: string,
    selectorKey?: string,
    defaultIdentityKey?: string,
  ): Promise<WasmStore> {
    try {
      const addon = await Store.open(name, selectorKey, defaultIdentityKey);
      if (!(addon instanceof WasmAddon))
        throw new EmbeddedInvariantError("the store is not the browser module's");
      return new WasmStore(addon, new Host(), transfer, dialer);
    } catch (error) {
      throw storageError(error);
    }
  }
}
