import { EmbeddedUnsupportedError } from "../lib/error";
import type { Slot } from "../storage/slot";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

/**
 * React Native's secret slot ({@link Rule}): none yet. JavaScript holds no Keychain or Keystore
 * of its own, so the slot belongs in the module's native performer, which does not perform it
 * yet; every read is refused, and the store holds no device key.
 */
export class NativeSlot implements Slot {
  read(): Promise<Uint8Array | undefined> {
    return Promise.reject(new EmbeddedUnsupportedError("React Native keeps no secret slot yet"));
  }

  fill(): Promise<void> {
    return Promise.reject(new EmbeddedUnsupportedError("React Native keeps no secret slot yet"));
  }
}
